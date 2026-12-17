use std::time::Duration;

use x100_core::fold::{DaemonState, ProjectState};
use x100_core::id::{RunId, TaskId};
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

pub fn is_active(p: &ProjectState, key: &ThreadKey, info: Option<&ThreadInfo>) -> bool {
    let Some(lease) = p.live_lease_of(key.run).and_then(|id| p.lease(id)) else {
        return false;
    };
    if lease.state == x100_core::run::LeaseState::Warm
        || !p.run(key.run).is_some_and(|r| r.is_open())
    {
        return false;
    }
    !key.is_child()
        || info.is_some_and(|i| {
            i.state == ThreadState::Running && i.started.is_none_or(|start| start >= lease.started)
        })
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
    pub task: Option<(TaskId, String)>,
    pub model: String,
    pub status: String,
    pub facts: Vec<(&'static str, String)>,
    pub partial: Option<String>,
}

impl Header {
    pub fn line(&self) -> String {
        [
            Some(self.title.clone()),
            self.task.as_ref().map(|(_, code)| code.clone()),
            Some(self.model.clone()).filter(|m| !m.is_empty()),
            Some(self.status.to_owned()),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" \u{b7} ")
    }
}

pub fn waiting_on(info: &ThreadInfo, view: &View) -> usize {
    view.blocks
        .iter()
        .filter(
            |b| matches!(b, Block::Subagent(s) if sub_state(s, live(info)) == SubState::Working),
        )
        .count()
}

fn status(p: &ProjectState, info: &ThreadInfo, view: Option<&View>) -> String {
    if info.key.is_child() && live(info) && !is_active(p, &info.key, Some(info)) {
        return "ended".to_owned();
    }
    match view.map_or(0, |v| waiting_on(info, v)) {
        0 => run_state(info).to_owned(),
        1 => "waiting on a subagent".to_owned(),
        n => format!("waiting on {n} subagents"),
    }
}

pub fn header(p: &ProjectState, d: &DaemonState, info: &ThreadInfo, view: Option<&View>) -> Header {
    let status = status(p, info, view);
    let facts = [
        (
            "Account",
            info.harness
                .and_then(|h| d.harness(h))
                .map(|h| words::harness_account(d, h)),
        ),
        ("Kind", info.kind.clone()),
        ("Model", info.model.clone()),
        ("Effort", info.effort.map(|e| words::effort(e).to_owned())),
        (
            "State",
            Some(super::fold::with_first(&status, |c| {
                c.to_uppercase().collect()
            })),
        ),
    ]
    .into_iter()
    .filter_map(|(name, value)| Some((name, value?)))
    .collect();
    let partial = match &info.capture {
        Capture::Partial { why } => {
            Some(format!("This capture is partial: {}.", partial_words(why)))
        }
        Capture::Whole => None,
    };
    if info.key.is_child() {
        return Header {
            title: info
                .description
                .as_deref()
                .map(|t| one_line(t, 120))
                .or_else(|| info.kind.clone())
                .unwrap_or_else(|| "Subagent".into()),
            task: None,
            model: [info.kind.clone(), info.model.clone()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" \u{b7} "),
            status,
            facts,
            partial,
        };
    }
    let fallback = run_title(p, info);
    let run = p.run(info.key.run).map(|r| &r.run);
    let task = info
        .task
        .or_else(|| run.and_then(|r| r.task))
        .filter(|t| p.task(*t).is_some())
        .map(|t| {
            let code = crate::roadmap::task_numbers(p)
                .get(&t)
                .map_or_else(|| t.to_string(), |n| crate::roadmap::task_code(*n));
            (t, code)
        });
    Header {
        title: run.map_or(fallback.clone(), |r| {
            one_line(&crate::team_view::label(p, r, &fallback), 80)
        }),
        task,
        model: model_line(info, info.harness.map(|h| words::harness(d, h))),
        status,
        facts,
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
