use std::collections::BTreeSet;
use std::time::Duration;

use x100_core::capacity::Priority;
use x100_core::fold::ProjectState;
use x100_core::size::{SIZE_MAX, SIZE_MIN, Size};
use x100_core::task::{Level, task_code};
use x100_core::task_search::{ALL, TaskFilter, TaskStatus, number_of};
use x100_core::time::Timestamp;

use crate::words;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Form {
    #[default]
    Table,
    Timeline,
    Chart,
}

impl Form {
    pub const EVERY: [Form; 3] = [Form::Table, Form::Timeline, Form::Chart];

    pub fn label(self) -> &'static str {
        match self {
            Form::Table => "Table",
            Form::Timeline => "Timeline",
            Form::Chart => "Chart",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Column {
    Task,
    Workers,
    Status,
}

impl Column {
    pub const EVERY: [Column; 3] = [Column::Task, Column::Workers, Column::Status];

    pub fn label(self) -> &'static str {
        match self {
            Column::Task => "Task",
            Column::Workers => "Workers",
            Column::Status => "Status",
        }
    }

    pub fn fields(self) -> &'static [Field] {
        match self {
            Column::Task => &[
                Field::Level,
                Field::Priority,
                Field::Size,
                Field::Under,
                Field::Spec,
                Field::Opened,
            ],
            Column::Workers => &[Field::Assignee],
            Column::Status => &[Field::Status],
        }
    }

    pub fn is_set(self, filter: &TaskFilter) -> bool {
        self.fields().iter().any(|f| f.is_set(filter))
    }

    pub fn clear(self, filter: &mut TaskFilter) {
        for f in self.fields() {
            f.clear(filter);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    Status,
    Assignee,
    Level,
    Priority,
    Size,
    Under,
    Spec,
    Opened,
}

pub const OPENED: [(&str, Duration); 3] = [
    ("Last 24 hours", Duration::from_secs(24 * 3600)),
    ("Last 7 days", Duration::from_secs(7 * 24 * 3600)),
    ("Last 30 days", Duration::from_secs(30 * 24 * 3600)),
];

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Value {
    Status(TaskStatus),
    Assignee(String),
    Level(Level),
    Priority(Priority),
    Size(Size),
    Under(String),
    Spec(String),
    Opened(Duration),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub label: String,
    pub value: Value,
    pub on: bool,
}

impl Field {
    pub const EVERY: [Field; 8] = [
        Field::Status,
        Field::Assignee,
        Field::Level,
        Field::Priority,
        Field::Size,
        Field::Under,
        Field::Spec,
        Field::Opened,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Field::Status => "Status",
            Field::Assignee => "Assignee",
            Field::Level => "Level",
            Field::Priority => "Priority",
            Field::Size => "Size",
            Field::Under => "Under",
            Field::Spec => "Spec",
            Field::Opened => "Opened",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Field::Status => "status",
            Field::Assignee => "assignee",
            Field::Level => "level",
            Field::Priority => "priority",
            Field::Size => "size",
            Field::Under => "under",
            Field::Spec => "spec",
            Field::Opened => "opened",
        }
    }

    pub fn column(self) -> Column {
        Column::EVERY
            .into_iter()
            .find(|c| c.fields().contains(&self))
            .expect("every field has a column")
    }

    pub fn takes_many(self) -> bool {
        !matches!(self, Field::Under | Field::Spec | Field::Opened)
    }

    pub fn is_set(self, f: &TaskFilter) -> bool {
        match self {
            Field::Status => !f.status.is_empty(),
            Field::Assignee => !f.assignee.is_empty(),
            Field::Level => !f.level.is_empty(),
            Field::Priority => !f.priority.is_empty(),
            Field::Size => !f.size.is_empty(),
            Field::Under => f.under.is_some(),
            Field::Spec => f.spec.is_some(),
            Field::Opened => f.opened_after.is_some(),
        }
    }

    pub fn clear(self, f: &mut TaskFilter) {
        match self {
            Field::Status => f.status.clear(),
            Field::Assignee => f.assignee.clear(),
            Field::Level => f.level.clear(),
            Field::Priority => f.priority.clear(),
            Field::Size => f.size.clear(),
            Field::Under => f.under = None,
            Field::Spec => f.spec = None,
            Field::Opened => f.opened_after = None,
        }
    }

    pub fn summary(self, p: &ProjectState, f: &TaskFilter, now: Timestamp) -> String {
        let on: Vec<String> = self
            .choices(p, f, now)
            .into_iter()
            .filter(|c| c.on)
            .map(|c| c.label)
            .collect();
        let all = self.choices(p, &TaskFilter::default(), now).len();
        let said = match on.len() {
            0 => "any".to_owned(),
            1 | 2 => on.join(", "),
            n => format!("{n} of {all}"),
        };
        format!("{}: {said}", self.label())
    }

    pub fn choices(self, p: &ProjectState, f: &TaskFilter, now: Timestamp) -> Vec<Choice> {
        let choice = |label: String, value: Value, on: bool| Choice { label, value, on };
        match self {
            Field::Status => ALL
                .iter()
                .map(|s| choice(s.label().into(), Value::Status(*s), f.status.contains(s)))
                .collect(),
            Field::Assignee => {
                let roles: BTreeSet<&str> = p.agents().map(|a| a.role.as_str()).collect();
                roles
                    .into_iter()
                    .map(|r| {
                        let on = f.assignee.iter().any(|a| a.eq_ignore_ascii_case(r));
                        choice(r.into(), Value::Assignee(r.into()), on)
                    })
                    .collect()
            }
            Field::Level => [Level::Epic, Level::Story, Level::Task]
                .into_iter()
                .map(|l| choice(l.label().into(), Value::Level(l), f.level.contains(&l)))
                .collect(),
            Field::Priority => [Priority::Urgent, Priority::Normal, Priority::Later]
                .into_iter()
                .map(|pr| {
                    let mut label = words::priority(pr).to_owned();
                    label[..1].make_ascii_uppercase();
                    choice(label, Value::Priority(pr), f.priority.contains(&pr))
                })
                .collect(),
            Field::Size => (SIZE_MIN..=SIZE_MAX)
                .filter_map(|n| Size::new(n).ok())
                .map(|s| {
                    choice(
                        format!("{} {}", s.badge(), s.name()),
                        Value::Size(s),
                        f.size.contains(&s),
                    )
                })
                .collect(),
            Field::Under => p
                .opened_tasks()
                .into_iter()
                .filter(|t| !t.children.is_empty())
                .map(|t| {
                    let id = t.task.id.to_string();
                    let code = number_of(p, t.task.id).map(task_code).unwrap_or_default();
                    let on = f
                        .under
                        .as_deref()
                        .is_some_and(|u| u == id || u.eq_ignore_ascii_case(&code));
                    choice(format!("{code} {}", t.task.title), Value::Under(id), on)
                })
                .collect(),
            Field::Spec => {
                let mut named: Vec<String> = Vec::new();
                for t in p.opened_tasks() {
                    let codes = t.task.spec_ids.iter().filter_map(|id| {
                        let s = p.spec_entity(*id)?;
                        Some(s.spec.code.clone().unwrap_or_else(|| s.spec.title.clone()))
                    });
                    let parts = t
                        .task
                        .spec_links()
                        .into_iter()
                        .filter_map(|part| part.item.or(part.section));
                    for n in codes.chain(parts) {
                        if !named.contains(&n) {
                            named.push(n);
                        }
                    }
                }
                named
                    .into_iter()
                    .map(|n| {
                        let on = f.spec.as_deref() == Some(n.as_str());
                        choice(n.clone(), Value::Spec(n), on)
                    })
                    .collect()
            }
            Field::Opened => {
                let nearest = opened_choice(f, now);
                OPENED
                    .iter()
                    .map(|(label, span)| {
                        choice(
                            (*label).into(),
                            Value::Opened(*span),
                            nearest == Some(*span),
                        )
                    })
                    .collect()
            }
        }
    }
}

pub fn toggle(f: &mut TaskFilter, value: &Value, now: Timestamp) {
    fn flip<T: PartialEq + Clone>(list: &mut Vec<T>, v: &T) {
        match list.iter().position(|x| x == v) {
            Some(i) => {
                list.remove(i);
            }
            None => list.push(v.clone()),
        }
    }
    fn one(slot: &mut Option<String>, v: &str) {
        *slot = (slot.as_deref() != Some(v)).then(|| v.to_owned());
    }
    match value {
        Value::Status(s) => {
            flip(&mut f.status, s);
            f.status.sort_by_key(|s| ALL.iter().position(|a| a == s));
        }
        Value::Assignee(r) => match f.assignee.iter().position(|a| a.eq_ignore_ascii_case(r)) {
            Some(i) => {
                f.assignee.remove(i);
            }
            None => f.assignee.push(r.clone()),
        },
        Value::Level(l) => flip(&mut f.level, l),
        Value::Priority(p) => flip(&mut f.priority, p),
        Value::Size(s) => {
            flip(&mut f.size, s);
            f.size.sort();
        }
        Value::Under(id) => one(&mut f.under, id),
        Value::Spec(s) => one(&mut f.spec, s),
        Value::Opened(span) => {
            f.opened_after = (opened_choice(f, now) != Some(*span)).then(|| now - *span);
        }
    }
}

fn opened_choice(f: &TaskFilter, now: Timestamp) -> Option<Duration> {
    let gap = now.since(f.opened_after?);
    OPENED
        .iter()
        .min_by_key(|(_, span)| span.abs_diff(gap))
        .map(|(_, span)| *span)
}
