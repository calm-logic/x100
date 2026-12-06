use serde::{Deserialize, Serialize};

use crate::capacity::Priority;
use crate::comment::Said;
use crate::fold::ProjectState;
use crate::fold::TaskRecord;
use crate::id::{AgentId, SpecId, TaskId};
use crate::size::Size;
use crate::spec::SpecPart;
use crate::task::{Level, TaskState, task_code};
use crate::time::Timestamp;

pub const DEFAULT_LIMIT: usize = 20;
pub const MAX_LIMIT: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Cancelled,
    Open,
    Pending,
    InProgress,
    InReview,
    Done,
}

impl TaskStatus {
    pub fn of(_state: &ProjectState, task: &TaskRecord) -> TaskStatus {
        match &task.state {
            TaskState::Cancelled(..) => TaskStatus::Cancelled,
            TaskState::Open => TaskStatus::Open,
            TaskState::Pending(_) => TaskStatus::Pending,
            TaskState::InProgress(_) => TaskStatus::InProgress,
            TaskState::InReview(..) => TaskStatus::InReview,
            TaskState::PersonDone { .. } | TaskState::Done(..) => TaskStatus::Done,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            TaskStatus::Cancelled => "cancelled",
            TaskStatus::Open => "open",
            TaskStatus::Pending => "pending",
            TaskStatus::InProgress => "in_progress",
            TaskStatus::InReview => "in_review",
            TaskStatus::Done => "done",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            TaskStatus::Cancelled => "Cancelled",
            TaskStatus::Open => "Open",
            TaskStatus::Pending => "Pending",
            TaskStatus::InProgress => "In progress",
            TaskStatus::InReview => "In review",
            TaskStatus::Done => "Done",
        }
    }
}

pub fn status_words(state: &ProjectState, task: &TaskRecord) -> String {
    let status = TaskStatus::of(state, task).label();
    match task.state.review() {
        Some(r) => {
            let waiting = if task.state.worked_by().is_some() && !state.task_on(task.task.id) {
                ", waiting"
            } else {
                ""
            };
            format!("{status} · {}{waiting}", r.words())
        }
        None if task.state.worked_by().is_some() && !state.task_on(task.task.id) => {
            format!("{status} · waiting")
        }
        None => status.to_owned(),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TaskFilter {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub status: Vec<TaskStatus>,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "one_or_many"
    )]
    pub assignee: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub under: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "one_or_many"
    )]
    pub priority: Vec<Priority>,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "one_or_many"
    )]
    pub size: Vec<Size>,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "one_or_many"
    )]
    pub level: Vec<Level>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_after: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_before: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
}

pub const OPEN: [TaskStatus; 4] = [
    TaskStatus::Open,
    TaskStatus::Pending,
    TaskStatus::InProgress,
    TaskStatus::InReview,
];

pub const ALL: [TaskStatus; 6] = [
    TaskStatus::Open,
    TaskStatus::Pending,
    TaskStatus::InProgress,
    TaskStatus::InReview,
    TaskStatus::Done,
    TaskStatus::Cancelled,
];

impl TaskFilter {
    pub fn open() -> TaskFilter {
        TaskFilter {
            status: OPEN.to_vec(),
            ..TaskFilter::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        TaskFilter {
            limit: None,
            ..self.clone()
        } == TaskFilter::default()
    }
}

fn one_or_many<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany<T> {
        Many(Vec<T>),
        One(T),
    }
    Ok(match OneOrMany::deserialize(d)? {
        OneOrMany::Many(v) => v,
        OneOrMany::One(t) => vec![t],
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Search<'a> {
    pub matches: Vec<Numbered<'a>>,
    pub total: usize,
}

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

pub fn number_of(state: &ProjectState, id: TaskId) -> Option<usize> {
    state
        .opened_tasks()
        .iter()
        .position(|t| t.task.id == id)
        .map(|i| i + 1)
}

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

pub fn search<'a>(state: &'a ProjectState, filter: &TaskFilter) -> Result<Search<'a>, String> {
    let limit = match filter.limit {
        Some(0) => return Err("`limit` must be at least 1".into()),
        Some(n) => n.min(MAX_LIMIT),
        None => DEFAULT_LIMIT,
    };
    let matcher = Matcher::new(state, filter)?;
    let mut matches: Vec<Numbered<'a>> = state
        .opened_tasks()
        .into_iter()
        .enumerate()
        .map(|(i, task)| Numbered {
            number: i + 1,
            task,
        })
        .filter(|n| matcher.matches(state, *n))
        .collect();
    let total = matches.len();
    matches.truncate(limit);
    Ok(Search { matches, total })
}

pub struct Matcher {
    filter: TaskFilter,
    parent: Option<TaskId>,
    under: Option<TaskId>,
    assignees: Option<Vec<AgentId>>,
    spec: Option<SpecMatch>,
    query: Option<String>,
}

impl Matcher {
    pub fn new(state: &ProjectState, filter: &TaskFilter) -> Result<Matcher, String> {
        let task = |r: &Option<String>| -> Result<Option<TaskId>, String> {
            r.as_deref()
                .map(|r| find(state, r).map(|n| n.task.task.id))
                .transpose()
        };
        let assignees = if filter.assignee.is_empty() {
            None
        } else {
            let mut ids = Vec::new();
            for named in &filter.assignee {
                if !named.eq_ignore_ascii_case("builder") {
                    ids.extend(assignees(state, named)?);
                }
            }
            Some(ids)
        };
        Ok(Matcher {
            parent: task(&filter.parent)?,
            under: task(&filter.under)?,
            assignees,
            spec: filter.spec.as_deref().map(|s| SpecMatch::new(state, s)),
            query: filter
                .query
                .as_deref()
                .map(str::trim)
                .filter(|q| !q.is_empty())
                .map(str::to_lowercase),
            filter: filter.clone(),
        })
    }

    pub fn matches(&self, state: &ProjectState, numbered: Numbered<'_>) -> bool {
        let f = &self.filter;
        let task = numbered.task;
        if !f.status.is_empty() && !f.status.contains(&TaskStatus::of(state, task)) {
            return false;
        }
        if self.parent.is_some() && task.task.parent != self.parent {
            return false;
        }
        if let Some(top) = self.under
            && !ancestors(state, task).any(|a| a == top)
        {
            return false;
        }
        if let Some(ids) = &self.assignees {
            let holder = task.state.assignment().map(|a| a.assignee);
            if !(task.assigned_to_builder
                && f.assignee.iter().any(|s| s.eq_ignore_ascii_case("builder"))
                || !task.assigned_to_builder && holder.is_some_and(|h| ids.contains(&h)))
            {
                return false;
            }
        }
        if !f.priority.is_empty() && !f.priority.contains(&task.priority) {
            return false;
        }
        if !f.size.is_empty() && !task.size.is_some_and(|s| f.size.contains(&s)) {
            return false;
        }
        if !f.level.is_empty() && !f.level.contains(&level_of(state, task)) {
            return false;
        }
        if f.opened_after.is_some_and(|t| task.opened < t)
            || f.opened_before.is_some_and(|t| task.opened >= t)
        {
            return false;
        }
        if let Some(spec) = &self.spec
            && !spec.matches(task)
        {
            return false;
        }
        if let Some(q) = &self.query
            && !words_in(state, numbered, q)
        {
            return false;
        }
        true
    }
}

pub fn ancestors<'a>(
    state: &'a ProjectState,
    task: &TaskRecord,
) -> impl Iterator<Item = TaskId> + 'a {
    let mut next = task.task.parent;
    std::iter::from_fn(move || {
        let at = next?;
        next = state.task(at).and_then(|t| t.task.parent);
        Some(at)
    })
}

pub(crate) fn level_of(state: &ProjectState, task: &TaskRecord) -> Level {
    Level::at(ancestors(state, task).count())
}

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

    fn matches(&self, task: &TaskRecord) -> bool {
        if task.task.spec_ids.iter().any(|id| self.ids.contains(id)) {
            return true;
        }
        task.task
            .spec_links()
            .iter()
            .any(|part| part_is(part, &self.words))
    }
}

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
