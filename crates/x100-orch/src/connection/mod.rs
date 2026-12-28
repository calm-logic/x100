mod end;
mod ingest;
mod lifecycle;
mod prose;
mod streams;
mod turn;

pub(crate) use end::{Exit, checkpoint_since, checkpointed};
pub(crate) use lifecycle::run;
pub(crate) use prose::{Block, Words, cut_off_after};

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::oneshot;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::harness::{Blocked, ModelOffer};
use x100_core::id::{AgentId, InboxItemId, RunId, TaskId};
use x100_core::party::Actor;
use x100_core::run::{
    Failure, Handoff, Lease, LeaseEvent, LeaseGrant, OverShare, PlannedReason, RetireReason,
};
use x100_core::task::TaskEvent;
use x100_core::thread::{ItemBody, ThreadItem};
use x100_core::time::Timestamp;
use x100_harness::terminal::Size;
use x100_harness::{ConnectionControl, StartError};
use x100_router::Choice;

use crate::Shared;
use crate::branches::{self, Ready};
use crate::ctx::{Events, ProjectCtx, git_of};
use crate::redact;
use crate::store::blocking;
use crate::tools::Tool;

pub(crate) enum Cmd {
    Inbox,
    Turn {
        items: Vec<InboxItemId>,
        carried: BTreeSet<TaskId>,
    },
    Stop(How, oneshot::Sender<()>),
    End(RetireReason, Option<OverShare>, oneshot::Sender<()>),
    Compact(Option<OverShare>),
    Resize(Size, oneshot::Sender<bool>),
    Interrupt(oneshot::Sender<bool>),
    CaughtUp {
        settled: bool,
        ack: oneshot::Sender<()>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum How {
    Halt,
    Shutdown,
    TakenBack,
}

pub(crate) struct Start {
    pub agent: AgentId,
    pub lease: Lease,
    pub task: Option<TaskId>,
    pub run_task: Option<TaskId>,
    pub choice: Choice,
    pub first: Vec<InboxItemId>,
    pub carried: BTreeSet<TaskId>,
    pub handoff: Option<Handoff>,
    pub resume: Option<Resume>,
    pub not_resumed: x100_core::run::NotResumed,
    pub too_long: Option<TooLong>,
}

pub(crate) struct Resume {
    pub from: Lease,
    pub session: String,
    pub dir: Option<std::path::PathBuf>,
    pub task: Option<TaskId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TooLong {
    pub window: u64,
    pub prompt: Prompt,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Prompt {
    pub initial: usize,
    pub turns: usize,
}

impl TooLong {
    pub(crate) fn caps(self, window: u64) -> Option<Prompt> {
        (window <= self.window).then_some(Prompt {
            initial: self.prompt.initial / 2,
            turns: self.prompt.turns / 2,
        })
    }

    pub(crate) fn tighter(self, other: TooLong) -> TooLong {
        TooLong {
            window: self.window.max(other.window),
            prompt: Prompt {
                initial: self.prompt.initial.min(other.prompt.initial),
                turns: self.prompt.turns.min(other.prompt.turns),
            },
        }
    }
}

const LAST_TURN_CHECK: Duration = Duration::from_millis(100);

struct Turn {
    given: Vec<InboxItemId>,
    waits_before: usize,
    owed_look_before: bool,
    last_text: Option<String>,
    prose: prose::Prose,
    accepted: bool,
    steer_ready: bool,
}

struct Open {
    id: String,
    name: String,
    input: serde_json::Value,
    since: Timestamp,
}

fn x100_tool(name: &str) -> Option<Tool> {
    name.strip_prefix("mcp__x100__")
        .or_else(|| name.strip_prefix("mcp_x100_"))
        .and_then(Tool::named)
}

fn daemon_tool(name: &str) -> Option<Tool> {
    x100_tool(name).or_else(|| Tool::named(name))
}

fn scrub_daemon_call(body: &mut ItemBody, open: &[Open]) {
    match body {
        ItemBody::ToolCall { name, input, .. } => match daemon_tool(name) {
            Some(Tool::EnvHttp) => {
                *input = serde_json::json!({"request": "See the daemon's environment HTTP action"});
            }
            Some(Tool::RemoteRun) => leave_out(input, &["command"]),
            _ => {}
        },
        ItemBody::ToolResult {
            call,
            output,
            is_error: false,
        } => {
            let asked = open.iter().find(|o| o.id == *call);
            if asked
                .and_then(|o| daemon_tool(&o.name))
                .is_some_and(Tool::needs_a_machine)
            {
                *output = without_the_block(output);
            }
        }
        _ => {}
    }
}

fn without_the_block(output: &str) -> String {
    let Ok(mut reply) = serde_json::from_str::<serde_json::Value>(output) else {
        return "See the command's own block".into();
    };
    let shown_there = ["command", "stdout", "stderr", "output"];
    leave_out(&mut reply, &shown_there);
    if let Some(serde_json::Value::Array(runs)) = reply.get_mut("operations") {
        for run in runs {
            leave_out(run, &shown_there);
        }
    }
    reply.to_string()
}

fn leave_out(value: &mut serde_json::Value, keys: &[&str]) {
    if let serde_json::Value::Object(fields) = value {
        fields.retain(|key, _| !keys.contains(&key.as_str()));
    }
}

struct Actor_ {
    shared: Arc<Shared>,
    ctx: Arc<ProjectCtx>,
    agent: AgentId,
    lease: Lease,
    task: Option<TaskId>,
    grant: Option<LeaseGrant>,
    control: Option<ConnectionControl>,
    carried: BTreeSet<TaskId>,
    ended: bool,
    offer: Option<ModelOffer>,
    turn: Option<Turn>,
    screen: redact::Screen,
    open: Vec<Open>,
    handing_off: Option<(PlannedReason, Timestamp)>,
    long_cache: bool,
    observed_cache_ttl: Option<Duration>,
    interrupting: bool,
    too_long: Option<TooLong>,
    prompt: Prompt,
    pending_initial: Option<String>,
    login: Option<crate::sandbox::ShownLogin>,
    acting: Option<TaskId>,
    turns: u32,
    seq: u64,
    calls: HashMap<String, (u32, Option<TaskId>)>,
    streams: streams::Streams,
}

enum Recorded {
    Stored(Box<ThreadItem>),
    Duplicate,
    Failed,
}

impl Actor_ {
    async fn read<T: Send + 'static>(
        &self,
        f: impl FnOnce(&ProjectState) -> T + Send + 'static,
    ) -> T {
        let ctx = Arc::clone(&self.ctx);
        blocking(move || ctx.store.log.with_state(f)).await
    }

    async fn append(&self, events: Events) -> Result<(), String> {
        let ctx = Arc::clone(&self.ctx);
        blocking(move || ctx.writer().append(events).map(drop))
            .await
            .map_err(|e| format!("the log refused a connection's events: {e}"))
    }

    async fn ready(&self, items: &[InboxItemId]) -> Result<Ready, String> {
        let (ctx, agent, run, task, items) = (
            Arc::clone(&self.ctx),
            self.agent,
            self.lease.run,
            self.task,
            items.to_vec(),
        );
        blocking(move || ready_for(&ctx, agent, run, task, &items)).await
    }

    fn window(&self) -> u64 {
        self.offer.as_ref().map_or(200_000, |o| o.context_window)
    }

    async fn event(&self, event: LeaseEvent) -> Result<(), String> {
        let event = ProjectEvent::Lease {
            lease: self.lease,
            event,
        };
        self.append(vec![(Actor::Daemon, event)]).await
    }
}

pub(crate) fn prompt_accepted(s: &ProjectState, lease: Lease) -> Events {
    let receipt = s
        .lease(lease)
        .and_then(|d| x100_core::run::accepting(&d.state, d.receipts))
        .map(|event| (Actor::Daemon, ProjectEvent::Lease { lease, event }));
    let started = s.starts_on_accept(lease).map(|task| {
        let event = TaskEvent::Started;
        (Actor::Daemon, ProjectEvent::Task { task, event })
    });
    receipt.into_iter().chain(started).collect()
}

pub(crate) fn ready_for(
    ctx: &ProjectCtx,
    agent: AgentId,
    run: RunId,
    task: Option<TaskId>,
    items: &[InboxItemId],
) -> Result<Ready, String> {
    let (git, hands_out, refresh, review, branched) = ctx.store.log.with_state(|s| {
        let branched = s.branch_run(run, task);
        let refresh = task
            .filter(|t| branches::delivered(s, agent, *t, items))
            .map(|_| {
                s.runs_branches(run)
                    .find(|b| b.worker == agent)
                    .map(|b| b.id)
            });
        let review = s.review_run_of(agent).and_then(|r| {
            let reported = s.task(r.run.task?).and_then(|t| t.state.report());
            Some((
                r.run.id,
                reported
                    .and_then(|r| r.change.as_ref())
                    .map(|c| c.commit.clone()),
                r.run.task.is_some_and(|t| s.is_a_whole(t)),
            ))
        });
        (git_of(s), s.is_lead(agent), refresh, review, branched)
    });
    if let Some((r, commit, whole)) = review {
        return branches::ready_review(git.as_ref(), &ctx.store.scratch(), agent, r, commit, whole);
    }
    if let Some(run) = branched {
        return branches::ready_run(
            git.as_ref(),
            &ctx.store.scratch(),
            agent,
            branches::Work { run, task },
            refresh,
            &*ctx.clock,
        );
    }
    branches::ready(git.as_ref(), &ctx.store.scratch(), agent, hands_out)
}

fn error(detail: String) -> Failure {
    let provider = None;
    Failure::Error { detail, provider }
}

fn start_failure(e: StartError) -> Failure {
    let unusable = |why| Failure::Unusable {
        why,
        detail: e.to_string(),
    };
    match e {
        StartError::NoLogin => unusable(Blocked::LoginNeeded),
        StartError::Spawn(ref io) if io.kind() == std::io::ErrorKind::NotFound => {
            unusable(Blocked::ProgramMissing)
        }
        StartError::Failed { failure, .. } => failure,
        other => error(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_start_only_the_builder_can_mend_blocks_its_harness_and_others_do_not() {
        let missing = StartError::Spawn(std::io::Error::new(std::io::ErrorKind::NotFound, "gone"));
        assert_eq!(
            start_failure(missing).blocks(),
            Some(Blocked::ProgramMissing)
        );
        assert_eq!(
            start_failure(StartError::NoLogin).blocks(),
            Some(Blocked::LoginNeeded)
        );
        let denied = StartError::Spawn(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "no",
        ));
        assert_eq!(start_failure(denied).blocks(), None);
        assert_eq!(
            start_failure(StartError::Refused("too old".into())).blocks(),
            None
        );
    }
}
