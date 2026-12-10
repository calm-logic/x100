use std::time::Duration;

use x100_core::fold::{DaemonState, ProjectState};
use x100_core::id::RunId;
use x100_core::run::{Lease, LeaseStart, RunPurpose};
use x100_core::thread::{
    ActionBlock, Block, Capture, Partial, Step, SubEnd, Subagent, ThreadInfo, ThreadKey,
    ThreadState, View,
};
use x100_core::time::Timestamp;

use super::one_line;
use crate::words;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubState {
    Working,
    Done,
    Failed,
    Unfinished,
}

impl SubState {
    pub fn word(self) -> &'static str {
        match self {
            SubState::Working => "Working",
            SubState::Done => "Done",
            SubState::Failed => "Failed",
            SubState::Unfinished => "Unfinished",
        }
    }
}

pub fn sub_state(s: &Subagent, parent_live: bool) -> SubState {
    match &s.ended {
        Some((_, SubEnd::Completed { .. })) => SubState::Done,
        Some((_, SubEnd::Failed { .. })) => SubState::Failed,
        None if parent_live => SubState::Working,
        None => SubState::Unfinished,
    }
}

pub fn sub_title(s: &Subagent) -> String {
    s.description
        .as_deref()
        .map(|d| one_line(d, 120))
        .filter(|d| !d.is_empty())
        .or_else(|| s.kind.clone())
        .unwrap_or_else(|| "Subagent".into())
}

pub fn sub_elapsed(s: &Subagent, now: Timestamp) -> String {
    let to = s.ended.as_ref().map_or(now, |(at, _)| *at);
    let ms = to.as_millis().saturating_sub(s.at.as_millis());
    words::duration(Duration::from_millis(ms))
}

pub fn partial_words(why: &[Partial]) -> String {
    why.iter()
        .map(|p| match p {
            Partial::SummaryOnly => "only its summary was captured".to_owned(),
            Partial::Unattributed => "its call could not be told, so its work is kept apart".into(),
            Partial::Gap { detail } => format!("a gap: {detail}"),
        })
        .collect::<Vec<_>>()
        .join("; ")
}

pub fn step_words(s: &Step) -> String {
    match s {
        Step::Proposed => "proposed".into(),
        Step::Classified { risk, .. } => format!("rated {}", words::risk(*risk)),
        Step::Allowed => "allowed".into(),
        Step::Held => "held for you".into(),
        Step::Approved => "approved".into(),
        Step::Denied => "denied".into(),
        Step::CarriedOut => "carried out".into(),
        Step::EnvironmentHttp(e) => format!("HTTP operation {} · {:?}", e.operation_id, e.status),
        Step::Failed { error } => format!("failed: {}", one_line(error, 120)),
    }
}

pub fn action_line(a: &ActionBlock) -> String {
    let text = one_line(&a.brief.text, 160);
    let what = if text.starts_with(a.brief.kind.as_str()) {
        text
    } else {
        format!("{} {text}", a.brief.kind)
    };
    format!("x100 · {what} · {}", step_words(a.standing()))
}

pub fn live(info: &ThreadInfo) -> bool {
    matches!(info.state, ThreadState::Running | ThreadState::Idle)
}

pub struct Runs {
    pub active: Vec<ThreadInfo>,
    pub earlier: Vec<ThreadInfo>,
}

pub fn runs(threads: &[ThreadInfo]) -> Runs {
    let mut active: Vec<ThreadInfo> = Vec::new();
    let mut earlier: Vec<ThreadInfo> = Vec::new();
    for t in threads.iter().filter(|t| !t.key.is_child()) {
        if live(t) {
            active.push(t.clone());
        } else {
            earlier.push(t.clone());
        }
    }
    active.sort_by_key(|t| (t.started, t.key.run));
    earlier.sort_by_key(|t| std::cmp::Reverse((t.started, t.key.run)));
    Runs { active, earlier }
}

impl Runs {
    pub fn current(&self) -> Option<&ThreadInfo> {
        self.active.last().or_else(|| self.earlier.first())
    }

    pub fn find(&self, key: &ThreadKey) -> Option<&ThreadInfo> {
        self.active
            .iter()
            .chain(&self.earlier)
            .find(|t| &t.key == key)
    }
}

pub fn run_state(info: &ThreadInfo) -> &'static str {
    match info.state {
        ThreadState::Running => "running",
        ThreadState::Idle => "waiting",
        ThreadState::Ended => "ended",
        ThreadState::Failed => "failed",
        ThreadState::Unknown => "ended",
    }
}

pub fn is_work(p: &ProjectState, key: &ThreadKey) -> bool {
    p.run(key.run)
        .is_none_or(|r| matches!(r.run.purpose, RunPurpose::Work | RunPurpose::Lead))
}

pub fn number(p: &ProjectState, key: &ThreadKey, all: &[ThreadInfo]) -> usize {
    let held = p
        .agent(key.agent)
        .and_then(|a| {
            let mut runs: Vec<RunId> = Vec::new();
            for l in &a.leases {
                let work = p
                    .run(l.run)
                    .is_some_and(|r| matches!(r.run.purpose, RunPurpose::Work | RunPurpose::Lead));
                if work && !runs.contains(&l.run) {
                    runs.push(l.run);
                }
            }
            runs.iter().position(|r| *r == key.run)
        })
        .map(|i| i + 1);
    held.unwrap_or_else(|| {
        let mut runs: Vec<&ThreadInfo> = all.iter().filter(|t| !t.key.is_child()).collect();
        runs.sort_by_key(|t| (t.started, t.key.run));
        runs.iter()
            .position(|t| t.key.run == key.run)
            .map_or(0, |i| i + 1)
    })
}

pub(crate) fn run_title(p: &ProjectState, info: &ThreadInfo) -> String {
    if let Some(task) = info.task.and_then(|t| p.task(t)) {
        return one_line(&task.task.title, 80);
    }
    match p.lease(Lease::first(info.key.run)).map(|d| &d.grant.why) {
        Some(LeaseStart::NewTask { task }) => p
            .task(*task)
            .map_or_else(|| "A new task".into(), |t| one_line(&t.task.title, 80)),
        Some(LeaseStart::Wake) => "Woken by its inbox".into(),
        Some(LeaseStart::Handoff(_)) => "Carrying on the work".into(),
        Some(LeaseStart::Resumed { .. }) => "Resuming its session".into(),
        Some(LeaseStart::Continued { .. }) => "Continuing an earlier run".into(),
        None => "An earlier run".into(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    pub title: String,
    pub meta: String,
}

pub fn header(p: &ProjectState, d: &DaemonState, info: &ThreadInfo) -> Header {
    if info.key.is_child() {
        return Header {
            title: info
                .description
                .as_deref()
                .map(|t| one_line(t, 120))
                .or_else(|| info.kind.clone())
                .unwrap_or_else(|| "Subagent".into()),
            meta: [
                Some(words::project_name(Some(p))),
                info.kind.clone(),
                info.model.clone(),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" \u{b7} "),
        };
    }
    let mut parts = vec![words::project_name(Some(p))];
    if let Some(record) = p
        .run(info.key.run)
        .and_then(|r| r.latest())
        .and_then(|l| p.lease(l))
    {
        parts.push(words::machine(d, record.grant.machine));
    }
    let branch = info.task.and_then(|task| {
        p.task_branches(task)
            .find(|b| b.worker == info.key.agent)
            .map(|b| b.name.clone())
    });
    parts.extend(branch);
    let harness = info.harness.map(|h| words::harness(d, h));
    let ran = model_line(info, harness);
    if !ran.is_empty() {
        parts.push(ran);
    }
    Header {
        title: run_title(p, info),
        meta: parts.join(" \u{b7} "),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Foot {
    pub waiting: Option<String>,
    pub active: usize,
    pub total: usize,
    pub partial: Option<String>,
}

impl Foot {
    pub fn count(&self) -> String {
        format!("{}/{}", self.active, self.total)
    }
}

pub fn foot(info: &ThreadInfo, view: &View) -> Foot {
    let live = live(info);
    let subs: Vec<&Subagent> = view
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Subagent(s) => Some(s),
            _ => None,
        })
        .collect();
    let going = subs
        .iter()
        .filter(|s| sub_state(s, live) == SubState::Working)
        .count();
    let waiting = match (info.state, info.key.is_child()) {
        (ThreadState::Running | ThreadState::Idle, _) if going == 1 => {
            Some("Waiting on a subagent".to_owned())
        }
        (ThreadState::Running | ThreadState::Idle, _) if going > 1 => {
            Some(format!("Waiting on {going} subagents"))
        }
        (ThreadState::Running, _) => Some("Working".to_owned()),
        (ThreadState::Idle, _) => Some("Waiting for its next turn".to_owned()),
        (ThreadState::Failed, _) => Some("Failed".to_owned()),
        (ThreadState::Ended | ThreadState::Unknown, _) => Some("Ended".to_owned()),
    };
    let partial = match &info.capture {
        Capture::Partial { why } => Some(partial_words(why)),
        Capture::Whole => None,
    };
    Foot {
        waiting,
        active: usize::from(live) + going,
        total: 1 + subs.len(),
        partial,
    }
}

fn model_line(info: &ThreadInfo, harness: Option<String>) -> String {
    let mut parts: Vec<String> = Vec::new();
    match (harness, &info.model) {
        (Some(h), Some(m)) => parts.push(format!("{h} · {m}")),
        (Some(h), None) => parts.push(h),
        (None, Some(m)) => parts.push(m.clone()),
        (None, None) => {}
    }
    if let Some(e) = info.effort {
        parts.push(words::effort(e).to_lowercase());
    }
    parts.join(" · ")
}
