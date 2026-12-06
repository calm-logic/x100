use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::event::{Envelope, ProjectEvent};
use crate::fold::{ProjectState, Record};
use crate::id::TaskId;
use crate::task::TaskState;
use crate::task_search::{ALL, Matcher, Numbered, TaskFilter, TaskStatus};
use crate::time::Timestamp;

pub mod throughput;

const HOUR: u64 = 3_600_000;
const DAY: u64 = 24 * HOUR;

pub(crate) const MAX_BUCKETS: u64 = 400;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Range {
    #[serde(rename = "24h")]
    Day,
    #[default]
    #[serde(rename = "7d")]
    Week,
    #[serde(rename = "30d")]
    Month,
    #[serde(rename = "all")]
    All,
}

impl Range {
    pub const EVERY: [Range; 4] = [Range::Day, Range::Week, Range::Month, Range::All];

    pub fn label(self) -> &'static str {
        match self {
            Range::Day => "24h",
            Range::Week => "7d",
            Range::Month => "30d",
            Range::All => "All",
        }
    }

    fn span(self) -> Option<u64> {
        match self {
            Range::Day => Some(DAY),
            Range::Week => Some(7 * DAY),
            Range::Month => Some(30 * DAY),
            Range::All => None,
        }
    }

    fn bucket_for(span_ms: u64) -> u64 {
        const MINUTE: u64 = 60_000;
        [
            MINUTE,
            5 * MINUTE,
            15 * MINUTE,
            HOUR,
            6 * HOUR,
            DAY,
            7 * DAY,
            30 * DAY,
        ]
        .into_iter()
        .find(|b| span_ms.div_ceil(*b) <= 60)
        .unwrap_or(30 * DAY)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    pub range: Range,
    pub bucket: Option<Duration>,
    pub until: Timestamp,
    pub filter: TaskFilter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Count {
    pub status: TaskStatus,
    pub tasks: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bucket {
    pub start: Timestamp,
    pub end: Timestamp,
    pub counts: Vec<Count>,
}

impl Bucket {
    pub fn total(&self) -> u32 {
        self.counts.iter().map(|c| c.tasks).sum()
    }

    pub fn of(&self, status: TaskStatus) -> u32 {
        self.counts
            .iter()
            .find(|c| c.status == status)
            .map_or(0, |c| c.tasks)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Series {
    pub range: Range,
    pub bucket_ms: u64,
    pub buckets: Vec<Bucket>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskTimes {
    pub task: TaskId,
    pub opened: Timestamp,
    pub started: Option<Timestamp>,
    pub reported: Option<Timestamp>,
    pub finished: Option<Timestamp>,
}

pub fn series(
    events: impl IntoIterator<Item = Envelope<ProjectEvent>>,
    ask: Ask,
) -> Result<Series, String> {
    let mut events = events.into_iter().peekable();
    let first = events.peek().map_or(ask.until, |e| e.at);
    let span = ask
        .range
        .span()
        .unwrap_or_else(|| ask.until.as_millis().saturating_sub(first.as_millis()))
        .max(1);
    let bucket = match ask.bucket {
        Some(b) => u64::try_from(b.as_millis()).unwrap_or(u64::MAX),
        None => Range::bucket_for(span),
    };
    if bucket == 0 {
        return Err("a bucket must be at least a millisecond".into());
    }
    let n = span.div_ceil(bucket);
    if n > MAX_BUCKETS {
        return Err(format!(
            "{n} buckets of {bucket} ms are too many for this range: at most {MAX_BUCKETS}"
        ));
    }
    let ends: Vec<Timestamp> = (0..n)
        .rev()
        .map(|k| Timestamp::from_millis(ask.until.as_millis().saturating_sub(k * bucket)))
        .collect();
    let mut state = ProjectState::default();
    let mut buckets = Vec::with_capacity(ends.len());
    let take = |state: &ProjectState, end: Timestamp| Bucket {
        start: Timestamp::from_millis(end.as_millis().saturating_sub(bucket)),
        end,
        counts: counts(state, &ask.filter),
    };
    for e in events {
        while let Some(end) = ends.get(buckets.len())
            && e.at > *end
        {
            buckets.push(take(&state, *end));
        }
        if buckets.len() == ends.len() {
            break;
        }
        state.apply(&e).map_err(|e| e.to_string())?;
    }
    while let Some(end) = ends.get(buckets.len()) {
        buckets.push(take(&state, *end));
    }
    Ok(Series {
        range: ask.range,
        bucket_ms: bucket,
        buckets,
    })
}

fn counts(state: &ProjectState, filter: &TaskFilter) -> Vec<Count> {
    let mut tally = [0u32; ALL.len()];
    let Ok(matcher) = Matcher::new(state, filter) else {
        return Vec::new();
    };
    for (i, task) in state.opened_tasks().into_iter().enumerate() {
        let numbered = Numbered {
            number: i + 1,
            task,
        };
        if !matcher.matches(state, numbered) {
            continue;
        }
        let status = TaskStatus::of(state, task);
        if let Some(i) = ALL.iter().position(|s| *s == status) {
            tally[i] += 1;
        }
    }
    ALL.iter()
        .zip(tally)
        .filter(|(_, n)| *n > 0)
        .map(|(status, tasks)| Count {
            status: *status,
            tasks,
        })
        .collect()
}

pub fn times(
    events: impl IntoIterator<Item = Envelope<ProjectEvent>>,
) -> Result<Vec<TaskTimes>, String> {
    let mut state = ProjectState::default();
    #[allow(clippy::type_complexity)]
    let mut out: Vec<(
        TaskTimes,
        Option<(
            std::mem::Discriminant<TaskState>,
            Option<crate::task::ReviewState>,
        )>,
    )> = Vec::new();
    let mut at: std::collections::HashMap<TaskId, usize> = std::collections::HashMap::new();
    for e in events {
        let changes = state.apply(&e).map_err(|e| e.to_string())?;
        for record in changes.records {
            let Record::Task(id) = record else { continue };
            let Some(task) = state.task(id) else { continue };
            let i = *at.entry(id).or_insert_with(|| {
                let times = TaskTimes {
                    task: id,
                    opened: task.opened,
                    started: None,
                    reported: None,
                    finished: None,
                };
                out.push((times, None));
                out.len() - 1
            });
            let (t, was) = &mut out[i];
            let now = (std::mem::discriminant(&task.state), task.state.review());
            if *was == Some(now) {
                continue;
            }
            *was = Some(now);
            match task.state {
                TaskState::InProgress(_) => {
                    t.started.get_or_insert(e.at);
                    t.finished = None;
                }
                TaskState::InReview(_, _, crate::task::ReviewState::Requested) => {
                    t.reported = Some(e.at);
                    t.finished = None;
                }
                TaskState::InReview(..) => t.finished = None,
                TaskState::PersonDone { .. } | TaskState::Done(..) | TaskState::Cancelled(..) => {
                    t.finished = Some(e.at)
                }
                TaskState::Open | TaskState::Pending(_) => {
                    t.finished = None;
                }
            }
        }
    }
    Ok(out.into_iter().map(|(t, _)| t).collect())
}
