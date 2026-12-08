use std::collections::HashMap;

use x100_core::action::{Request, Risk};
use x100_core::fold::{Act, DaemonState, Key, ProjectState, Waiting, WaitingKind};
use x100_core::id::{ActionId, AgentId, MessageId, TaskId};
use x100_core::thread::ThreadKey;
use x100_core::time::Timestamp;

use crate::questions::{self, Card};
use crate::wording::{self, Names};

pub const LONGEST_REQUEST: usize = 4_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    pub action: ActionId,
    pub agent: AgentId,
    pub role: String,
    pub task: Option<(TaskId, String)>,
    pub run: Option<ThreadKey>,
    pub what: String,
    pub details: Vec<String>,
    pub risk: Option<Risk>,
    pub kind: String,
    pub why: String,
    pub merge: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    Approval(Approval),
    Question(Card),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub key: Key,
    pub since: Timestamp,
    pub body: Body,
}

impl Item {
    pub fn heading(&self) -> &str {
        match &self.body {
            Body::Approval(a) if a.merge => "Merge",
            Body::Approval(_) => "Approval",
            Body::Question(card) => &card.header,
        }
    }

    pub fn question(&self) -> Option<&Card> {
        match &self.body {
            Body::Question(card) => Some(card),
            Body::Approval(_) => None,
        }
    }

    pub fn approval(&self) -> Option<&Approval> {
        match &self.body {
            Body::Approval(a) => Some(a),
            Body::Question(_) => None,
        }
    }

    pub fn acts(&self) -> &'static [Act] {
        match &self.body {
            Body::Approval(a) if a.merge => &[Act::Review, Act::Approve, Act::SendBack],
            Body::Approval(_) => &[Act::Approve, Act::Deny],
            Body::Question(_) => &[Act::Answer],
        }
    }
}

pub fn items(p: &ProjectState, daemon: &DaemonState) -> Vec<Item> {
    let files = HashMap::new();
    let names = Names {
        project: p,
        daemon,
        files: &files,
    };
    let numbers = crate::roadmap::task_numbers(p);
    p.waiting()
        .into_iter()
        .filter_map(|w| item(p, &names, &numbers, w))
        .collect()
}

fn item(
    p: &ProjectState,
    names: &Names,
    numbers: &HashMap<TaskId, usize>,
    w: Waiting,
) -> Option<Item> {
    let body = match w.kind {
        WaitingKind::Held { action, .. } | WaitingKind::Merge { action, .. } => {
            Body::Approval(approval(p, names, numbers, action)?)
        }
        WaitingKind::Question { message } => Body::Question(questions::card(p.message(message)?)),
        _ => return None,
    };
    Some(Item {
        key: w.key(),
        since: w.since,
        body,
    })
}

fn approval(
    p: &ProjectState,
    names: &Names,
    numbers: &HashMap<TaskId, usize>,
    id: ActionId,
) -> Option<Approval> {
    let a = p.action(id)?;
    let request = &a.action.request;
    let (what, details) = exact(names, request);
    let run = match request {
        Request::Tool { lease, .. }
        | Request::Command { lease, .. }
        | Request::Egress { lease, .. } => p
            .lease(*lease)
            .map(|l| ThreadKey::run(a.action.agent, l.run.id)),
        Request::EnvironmentHttp(_) | Request::Merge { .. } => None,
    };
    let task = task_of(p, request).and_then(|t| {
        let record = p.task(t)?;
        let code = numbers.get(&t).copied().map(x100_core::task::task_code);
        let title = match code {
            Some(code) => format!("{code} {}", record.task.title),
            None => record.task.title.clone(),
        };
        Some((t, title))
    });
    let classified = a.classification.as_ref();
    Some(Approval {
        action: id,
        agent: a.action.agent,
        role: p
            .agent(a.action.agent)
            .map_or_else(|| "An agent".into(), |r| r.role.clone()),
        task,
        run,
        what,
        details,
        risk: classified.map(|c| c.risk),
        kind: classified.map_or_else(String::new, |c| wording::kind(c.kind).to_owned()),
        why: classified.map_or_else(String::new, |c| c.why.clone()),
        merge: matches!(request, Request::Merge { .. }),
    })
}

fn task_of(p: &ProjectState, request: &Request) -> Option<TaskId> {
    match request {
        Request::Merge { task } => Some(*task),
        Request::Tool { lease, .. }
        | Request::Command { lease, .. }
        | Request::Egress { lease, .. } => p.run(p.lease(*lease)?.run.id)?.run.task,
        Request::EnvironmentHttp(_) => None,
    }
}

fn exact(names: &Names, request: &Request) -> (String, Vec<String>) {
    let mut what = wording::request(names, request);
    let mut details = wording::request_details(names, request);
    if let Request::Command { command, .. } = request
        && (command.contains('\n') || command.chars().count() > 120)
    {
        let first = command.lines().next().unwrap_or_default();
        what = format!(
            "run {}\u{2026}",
            first.chars().take(100).collect::<String>()
        );
        details = command.lines().map(str::to_owned).collect();
    }
    (what, clip_middle(details))
}

pub fn clip_middle(lines: Vec<String>) -> Vec<String> {
    let total: usize = lines.iter().map(|l| l.chars().count() + 1).sum();
    if total <= LONGEST_REQUEST {
        return lines;
    }
    let half = LONGEST_REQUEST / 2;
    let (mut head, mut tail) = (Vec::new(), Vec::new());
    let (mut taken, mut from_end) = (0, 0);
    for line in &lines {
        let n = line.chars().count() + 1;
        if taken + n > half {
            break;
        }
        taken += n;
        head.push(line.clone());
    }
    for line in lines.iter().skip(head.len()).rev() {
        let n = line.chars().count() + 1;
        if from_end + n > half {
            break;
        }
        from_end += n;
        tail.push(line.clone());
    }
    tail.reverse();
    let left_out = total - taken - from_end;
    head.push(format!("{left_out} characters in the middle are not shown"));
    head.extend(tail);
    head
}

pub fn settle(items: &[Item], selected: Option<Key>, before: &[Key]) -> Option<Key> {
    let open = |key: &&Key| items.iter().any(|i| i.key == **key);
    if let Some(key) = selected {
        if open(&&key) {
            return Some(key);
        }
        if let Some(at) = before.iter().position(|b| *b == key) {
            return before[at + 1..]
                .iter()
                .find(open)
                .or_else(|| before[..at].iter().rev().find(open))
                .copied();
        }
    }
    items.first().map(|i| i.key)
}

pub fn position(items: &[Item], shown: Option<Key>) -> Option<usize> {
    let shown = shown?;
    items.iter().position(|i| i.key == shown)
}

pub fn step(items: &[Item], shown: Option<Key>, by: isize) -> Option<Key> {
    let at = position(items, shown)?;
    let to = at.checked_add_signed(by)?;
    items.get(to).map(|i| i.key)
}

pub fn reply_target(items: &[Item], shown: Option<Key>) -> Option<MessageId> {
    let shown = shown?;
    items
        .iter()
        .find(|i| i.key == shown)
        .and_then(Item::question)
        .map(|card| card.id)
}
