//! Task throughput over time (PRD-119, ADD-38): how many tasks were opened, done and cancelled in
//! each hour or day, how many reflections closed, and how many tasks were open at its end. It is
//! the project's own fold, replayed over its log as [`super::series`] is, and it counts the tasks
//! the Tasks view's one filter passes, so nothing is stored for it. The daemon answers
//! `tasks.throughput` with it, and the CLI and the builder's MCP server show that one answer, so
//! their numbers cannot differ.
//!
//! The rules, as the PRD and the ADD put them:
//!
//! - **Opened** counts every task at its opening, raised or assigned, reflections too.
//! - **Done** counts a task once, at the first merge that finishes it, a task handed on included:
//!   the agent that handed it on reviewed it. A task reopened and merged again is not counted
//!   again.
//! - **Reflections closed** counts a task closed with no merge, which only a reflection is. It is
//!   never in done.
//! - **Cancelled** counts each cancel that ends a task, from any status, a report cancelled at
//!   review included. A cancel of work handed on inside a task ends only the hand-off.
//! - **Open at end** counts the tasks opened by the end of the bucket and neither done, cancelled
//!   nor closed then. A reopen makes a done task open again from its time.
//! - **The filter** is read at each bucket's end, as the chart's is: a bucket counts what happened
//!   in it to the tasks the filter passes at its end, and `open_at_start` the tasks open and
//!   passing as the range starts.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::event::{Envelope, ProjectEvent};
use crate::fold::{ProjectState, Record};
use crate::id::TaskId;
use crate::task::{TaskEvent, TaskState};
use crate::task_search::{Matcher, Numbered, TaskFilter};
use crate::time::Timestamp;

/// The most rows one answer has: a year and more of hours, decades of days.
pub(crate) const MAX_ROWS: u64 = 10_000;

const HOUR_MS: u64 = 60 * 60 * 1000;
const DAY_MS: u64 = 24 * HOUR_MS;

/// How long each row of the series is. Buckets start on the hour or at midnight, in UTC.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Bucket {
    Hour,
    #[default]
    Day,
}

impl Bucket {
    pub const fn millis(self) -> u64 {
        match self {
            Bucket::Hour => HOUR_MS,
            Bucket::Day => DAY_MS,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Bucket::Hour => "hour",
            Bucket::Day => "day",
        }
    }

    /// The start of the bucket `at` falls in.
    pub const fn start_of(self, at: Timestamp) -> Timestamp {
        let ms = at.as_millis();
        Timestamp::from_millis(ms - ms % self.millis())
    }

    /// `at` if a bucket starts there, else the start of the next one.
    fn end_at(self, at: Timestamp) -> Timestamp {
        let start = self.start_of(at);
        if start == at {
            at
        } else {
            Timestamp::from_millis(start.as_millis().saturating_add(self.millis()))
        }
    }
}

impl FromStr for Bucket {
    type Err = String;

    fn from_str(s: &str) -> Result<Bucket, String> {
        match s.trim() {
            "hour" => Ok(Bucket::Hour),
            "day" => Ok(Bucket::Day),
            other => Err(format!("{other}: the bucket is hour or day")),
        }
    }
}

/// What to count: the bucket size and the range. `from` is where the range starts and `to` where
/// it ends, not included. Both are widened to whole buckets. Left out, `from` is the project's
/// first event and `to` is now: the project's whole life.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Range {
    #[serde(default)]
    pub bucket: Bucket,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Timestamp>,
}

/// One bucket of the series.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Row {
    /// When the bucket starts.
    pub start: Timestamp,
    pub opened: u32,
    pub done: u32,
    pub cancelled: u32,
    pub reflections_closed: u32,
    /// The tasks open at the bucket's end.
    pub open_at_end: u32,
}

/// The rows added up, with the tasks open as the range starts and as it ends.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Totals {
    pub opened: u32,
    pub done: u32,
    pub cancelled: u32,
    pub reflections_closed: u32,
    pub open_at_start: u32,
    pub open_at_end: u32,
}

/// The series over the range, widened to whole buckets: `from` is the first row's start and `to`
/// the last row's end. A range that starts and ends at one bucket edge has no rows.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Throughput {
    pub bucket: Bucket,
    pub from: Timestamp,
    pub to: Timestamp,
    pub rows: Vec<Row>,
    pub totals: Totals,
}

/// Why a range has no answer.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RangeError {
    #[error("the range ends at {to} before it starts at {from}")]
    Backwards { from: String, to: String },
    #[error(
        "the range has {rows} buckets, and an answer has at most {MAX_ROWS}: ask for days, or a \
         shorter range"
    )]
    TooLong { rows: u64 },
}

/// What one task event did to the counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Opened,
    Done,
    Cancelled,
    ReflectionClosed,
}

/// What the replay remembers of a task between its events.
#[derive(Debug, Clone, Copy)]
struct Track {
    open: bool,
    done: bool,
    reflected: bool,
}

/// What a throughput asks for: the range, the time it ends at when the range leaves its end out,
/// and the tasks counted, those the filter passes at each bucket's end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    pub range: Range,
    pub now: Timestamp,
    pub filter: TaskFilter,
}

/// Why there is no throughput: the range asked for, or a log the project's fold refuses.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Range(#[from] RangeError),
    #[error("{0}")]
    Log(String),
}

/// The tasks the filter passes in `state`, and how many of them are open. A filter naming a task
/// or an agent the project lacks yet passes none.
fn passing(state: &ProjectState, filter: &TaskFilter) -> (HashSet<TaskId>, u32) {
    let mut pass = HashSet::new();
    let mut open = 0;
    let matcher = if filter.is_empty() {
        None
    } else {
        match Matcher::new(state, filter) {
            Ok(m) => Some(m),
            Err(_) => return (pass, 0),
        }
    };
    for (i, task) in state.opened_tasks().into_iter().enumerate() {
        let numbered = Numbered {
            number: i + 1,
            task,
        };
        if matcher
            .as_ref()
            .is_some_and(|m| !m.matches(state, numbered))
        {
            continue;
        }
        pass.insert(task.task.id);
        open += u32::from(!task.state.is_finished());
    }
    (pass, open)
}

/// The throughput `ask` names, from the project's events in log order.
pub fn throughput(
    events: impl IntoIterator<Item = Envelope<ProjectEvent>>,
    ask: Ask,
) -> Result<Throughput, Error> {
    let Ask { range, now, filter } = ask;
    let bucket = range.bucket;
    let mut events = events.into_iter().peekable();
    let to = range.to.unwrap_or(now);
    let from = range
        .from
        .unwrap_or_else(|| events.peek().map_or(to, |e| e.at.min(to)));
    if from > to {
        return Err(RangeError::Backwards {
            from: label(bucket, from),
            to: label(bucket, to),
        }
        .into());
    }
    let (start, end) = (bucket.start_of(from), bucket.end_at(to));
    let size = bucket.millis();
    let count = (end.as_millis() - start.as_millis()) / size;
    if count > MAX_ROWS {
        return Err(RangeError::TooLong { rows: count }.into());
    }
    let mut rows: Vec<Row> = (0..count)
        .map(|i| Row {
            start: Timestamp::from_millis(start.as_millis() + i * size),
            opened: 0,
            done: 0,
            cancelled: 0,
            reflections_closed: 0,
            open_at_end: 0,
        })
        .collect();
    let row_end = |i: usize| Timestamp::from_millis(start.as_millis() + (i as u64 + 1) * size);

    let mut state = ProjectState::default();
    let mut tracks: HashMap<TaskId, Track> = HashMap::new();
    // The steps of the bucket being filled, counted at its end for the tasks the filter passes.
    let mut pending: Vec<(TaskId, Step)> = Vec::new();
    let mut filled = 0;
    let mut open_at_start = None;
    // The filter's answer at the last bucket's end, kept while no event changes the state.
    let mut last: Option<(HashSet<TaskId>, u32)> = None;
    let close = |row: &mut Row,
                 state: &ProjectState,
                 pending: &mut Vec<(TaskId, Step)>,
                 last: &mut Option<(HashSet<TaskId>, u32)>| {
        let (pass, open) = last.get_or_insert_with(|| passing(state, &filter));
        for (task, step) in pending.drain(..) {
            if !pass.contains(&task) {
                continue;
            }
            match step {
                Step::Opened => row.opened += 1,
                Step::Done => row.done += 1,
                Step::Cancelled => row.cancelled += 1,
                Step::ReflectionClosed => row.reflections_closed += 1,
            }
        }
        row.open_at_end = *open;
    };
    for e in events {
        if e.at >= start && open_at_start.is_none() {
            open_at_start = Some(passing(&state, &filter).1);
        }
        if e.at >= end {
            break;
        }
        while filled < rows.len() && e.at >= row_end(filled) {
            close(&mut rows[filled], &state, &mut pending, &mut last);
            filled += 1;
        }
        let changes = state.apply(&e).map_err(|e| Error::Log(e.to_string()))?;
        last = None;
        for record in changes.records {
            let Record::Task(id) = record else { continue };
            let Some(task) = state.task(id) else { continue };
            let now_open = !task.state.is_finished();
            let step = match tracks.get_mut(&id) {
                None => {
                    tracks.insert(
                        id,
                        Track {
                            open: now_open,
                            done: false,
                            reflected: false,
                        },
                    );
                    Some(Step::Opened)
                }
                Some(t) => {
                    let ends = t.open && !now_open;
                    t.open = now_open;
                    let closed = matches!(
                        &e.event,
                        ProjectEvent::Task { task, event: TaskEvent::Closed } if *task == id
                    );
                    match &task.state {
                        TaskState::PersonDone { .. } | TaskState::Done(..) if ends && closed => {
                            (!t.done && !std::mem::replace(&mut t.reflected, true))
                                .then_some(Step::ReflectionClosed)
                        }
                        TaskState::PersonDone { .. } | TaskState::Done(..) if ends => {
                            (!std::mem::replace(&mut t.done, true)).then_some(Step::Done)
                        }
                        TaskState::Cancelled(..) if ends => Some(Step::Cancelled),
                        _ => None,
                    }
                }
            };
            if let Some(step) = step
                && e.at >= start
            {
                pending.push((id, step));
            }
        }
    }
    let open_at_start = open_at_start.unwrap_or_else(|| passing(&state, &filter).1);
    while filled < rows.len() {
        close(&mut rows[filled], &state, &mut pending, &mut last);
        filled += 1;
    }
    let mut totals = Totals {
        open_at_start,
        open_at_end: rows.last().map_or(open_at_start, |r| r.open_at_end),
        ..Totals::default()
    };
    for row in &rows {
        totals.opened += row.opened;
        totals.done += row.done;
        totals.cancelled += row.cancelled;
        totals.reflections_closed += row.reflections_closed;
    }
    Ok(Throughput {
        bucket,
        from: start,
        to: end,
        rows,
        totals,
    })
}

/// Whether a time names the start of its range or the end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    From,
    /// An end covers the whole day or hour it names: `2026-12-03` ends at the start of 4 Dec.
    To,
}

/// Reads a UTC time as the CLI and the MCP tool take it: `2026-12-01`, or an hour as
/// `2026-12-01T13`, `2026-12-01T13:00` or `2026-12-01T13:00Z`.
pub fn parse_time(text: &str, edge: Edge) -> Result<Timestamp, String> {
    let bad = || {
        format!(
            "{text}: give a UTC day as 2026-12-01 or an hour as 2026-12-01T13:00 (minutes must \
             be 00)"
        )
    };
    let t = text.trim();
    let t = t.strip_suffix('Z').unwrap_or(t);
    let (date, hour) = match t.split_once('T') {
        Some((d, h)) => (d, Some(h)),
        None => (t, None),
    };
    let num = |s: &str, len: usize| -> Result<i64, String> {
        if s.len() == len && s.bytes().all(|b| b.is_ascii_digit()) {
            s.parse().map_err(|_| bad())
        } else {
            Err(bad())
        }
    };
    let parts: Vec<&str> = date.split('-').collect();
    let [y, m, d] = parts.as_slice() else {
        return Err(bad());
    };
    let (y, m, d) = (num(y, 4)?, num(m, 2)?, num(d, 2)?);
    let days = days_from_civil(y, m, d);
    if y < 1970 || civil_from_days(days) != (y, m, d) {
        return Err(bad());
    }
    let mut ms = days as u64 * DAY_MS;
    let unit = match hour {
        None => DAY_MS,
        Some(h) => {
            let (h, min) = match h.split_once(':') {
                Some((h, min)) => (h, Some(min)),
                None => (h, None),
            };
            let h = num(h, 2)?;
            if h > 23 || min.is_some_and(|m| m != "00") {
                return Err(bad());
            }
            ms += h as u64 * HOUR_MS;
            HOUR_MS
        }
    };
    Ok(Timestamp::from_millis(match edge {
        Edge::From => ms,
        Edge::To => ms + unit,
    }))
}

/// A bucket's start as the series shows it, in UTC: `2026-12-01` for a day, `2026-12-01T13:00Z`
/// for an hour. [`parse_time`] reads it back.
pub fn label(bucket: Bucket, at: Timestamp) -> String {
    let ms = at.as_millis();
    let (y, m, d) = civil_from_days((ms / DAY_MS) as i64);
    match bucket {
        Bucket::Day => format!("{y:04}-{m:02}-{d:02}"),
        Bucket::Hour => format!("{y:04}-{m:02}-{d:02}T{:02}:00Z", ms % DAY_MS / HOUR_MS),
    }
}

impl fmt::Display for Bucket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Days since 1970-01-01 of a civil date (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil date of a day since 1970-01-01 (Howard Hinnant's algorithm).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

#[cfg(test)]
mod tests;
