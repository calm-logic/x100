use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use x100_core::appearance::Appearance;
use x100_core::capacity::Priority;
use x100_core::fold::{ProjectState, TaskRecord};
use x100_core::id::{AgentId, TaskId};
use x100_core::task::TaskState;
use x100_core::task_history::TaskTimes;
use x100_core::task_search::{Matcher, Numbered, TaskFilter, TaskStatus, ancestors};
use x100_core::time::Timestamp;

const SLOT_SHARE: u64 = 24;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Timeline {
    pub from: Timestamp,
    pub now: Timestamp,
    pub until: Timestamp,
    pub lanes: Vec<Lane>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lane {
    pub agent: Option<AgentId>,
    pub name: String,
    pub appearance: Option<Appearance>,
    pub tasks: usize,
    pub collapsed: bool,
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub id: TaskId,
    pub number: usize,
    pub depth: usize,
    pub title: String,
    pub status: TaskStatus,
    pub bar: Option<Bar>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bar {
    pub from: Timestamp,
    pub to: Timestamp,
    pub planned: bool,
}

fn run_order(t: &TaskRecord, times: Option<&TaskTimes>) -> (u8, u8, u64, usize) {
    let urgency = match t.priority {
        Priority::Urgent => 0,
        Priority::Normal => 1,
        Priority::Later => 2,
    };
    let started = times.and_then(|t| t.started).map_or(0, |s| s.as_millis());
    match &t.state {
        TaskState::PersonDone { .. } | TaskState::Done(..) | TaskState::Cancelled(..) => {
            (0, 0, started, t.seq)
        }
        TaskState::InProgress(_) | TaskState::InReview(..) => (1, 0, started, t.seq),
        TaskState::Pending(_) => (2, urgency, t.queued.map_or(0, |q| q.at.as_millis()), t.seq),
        TaskState::Open => (3, urgency, 0, t.seq),
    }
}

pub fn lay_out(
    p: &ProjectState,
    filter: &TaskFilter,
    times: &[TaskTimes],
    now: Timestamp,
    collapsed: &[Option<AgentId>],
) -> Timeline {
    let times: HashMap<TaskId, &TaskTimes> = times.iter().map(|t| (t.task, t)).collect();
    let numbers: HashMap<TaskId, usize> = p
        .opened_tasks()
        .iter()
        .enumerate()
        .map(|(i, t)| (t.task.id, i + 1))
        .collect();
    let mut shown: Vec<&TaskRecord> = Vec::new();
    if let Ok(matcher) = Matcher::new(p, filter) {
        for (i, task) in p.opened_tasks().into_iter().enumerate() {
            if matches!(task.state, TaskState::Cancelled(_, None)) {
                continue;
            }
            if matcher.matches(
                p,
                Numbered {
                    number: i + 1,
                    task,
                },
            ) {
                shown.push(task);
            }
        }
    }

    let started = |t: &TaskRecord| times.get(&t.task.id).and_then(|x| x.started);
    let earliest = shown
        .iter()
        .map(|t| started(t).unwrap_or(t.opened))
        .min()
        .unwrap_or(now)
        .min(now);
    let slot = (now.as_millis().saturating_sub(earliest.as_millis()) / SLOT_SHARE).max(60_000);
    let mut by_lane: BTreeMap<(bool, String, Option<AgentId>), Vec<&TaskRecord>> = BTreeMap::new();
    for t in &shown {
        let agent = t.state.assignment().map(|a| a.assignee);
        let name = agent
            .and_then(|a| p.agent(a))
            .map_or_else(|| "Not assigned".to_owned(), |a| a.role.clone());
        by_lane
            .entry((agent.is_none(), name, agent))
            .or_default()
            .push(t);
    }
    let mut until = now;
    let mut lanes = Vec::new();
    for ((_, name, agent), mut tasks) in by_lane {
        tasks.sort_by_key(|t| run_order(t, times.get(&t.task.id).copied()));
        let mut bars: HashMap<TaskId, Bar> = HashMap::new();
        let mut next = now;
        for t in &tasks {
            let when = times.get(&t.task.id);
            let planned = matches!(t.state, TaskState::Open | TaskState::Pending(_));
            let bar = if planned {
                let from = next;
                next = from + Duration::from_millis(slot);
                Bar {
                    from,
                    to: next,
                    planned,
                }
            } else {
                let from = started(t).unwrap_or(t.opened);
                let to = when
                    .and_then(|w| w.finished)
                    .or(t.done_at)
                    .unwrap_or(now)
                    .max(from + Duration::from_millis(slot / 4));
                Bar { from, to, planned }
            };
            until = until.max(bar.to);
            bars.insert(t.task.id, bar);
        }
        let count = tasks.len();
        let folded = collapsed.contains(&agent);
        let lines = if folded {
            Vec::new()
        } else {
            grouped(p, &tasks, &bars, &numbers)
        };
        lanes.push(Lane {
            agent,
            appearance: agent.and_then(|a| p.agent(a)).map(|a| a.appearance),
            name,
            tasks: count,
            collapsed: folded,
            lines,
        });
    }
    Timeline {
        from: earliest,
        now,
        until,
        lanes,
    }
}

fn grouped(
    p: &ProjectState,
    tasks: &[&TaskRecord],
    bars: &HashMap<TaskId, Bar>,
    numbers: &HashMap<TaskId, usize>,
) -> Vec<Line> {
    #[derive(Default)]
    struct Node {
        children: Vec<TaskId>,
    }
    let mut nodes: HashMap<Option<TaskId>, Node> = HashMap::new();
    for t in tasks {
        let mut path: Vec<TaskId> = ancestors(p, t).collect();
        path.reverse();
        path.push(t.task.id);
        let mut above = None;
        for id in path {
            let node = nodes.entry(above).or_default();
            if !node.children.contains(&id) {
                node.children.push(id);
            }
            above = Some(id);
        }
    }
    let mut out = Vec::new();
    let mut stack: Vec<(TaskId, usize)> = nodes
        .get(&None)
        .map(|n| n.children.iter().rev().map(|c| (*c, 0)).collect())
        .unwrap_or_default();
    while let Some((id, depth)) = stack.pop() {
        let Some(t) = p.task(id) else { continue };
        out.push(Line {
            id,
            number: numbers.get(&id).copied().unwrap_or(0),
            depth,
            title: t.task.title.clone(),
            status: TaskStatus::of(p, t),
            bar: bars.get(&id).copied(),
        });
        if let Some(n) = nodes.get(&Some(id)) {
            stack.extend(n.children.iter().rev().map(|c| (*c, depth + 1)));
        }
    }
    out
}

impl Timeline {
    pub fn place(&self, at: Timestamp) -> f32 {
        let span = self
            .until
            .as_millis()
            .saturating_sub(self.from.as_millis())
            .max(1);
        (at.as_millis().saturating_sub(self.from.as_millis()) as f64 / span as f64).clamp(0., 1.)
            as f32
    }
}
