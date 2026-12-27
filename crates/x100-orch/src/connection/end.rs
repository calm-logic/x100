use std::sync::Arc;

use x100_core::agent::AgentState;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::git::CommitId;
use x100_core::harness::{Blocked, HarnessModel, ProviderFailure};
use x100_core::id::{AgentId, RunId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::job::JobEvent;
use x100_core::party::Actor;
use x100_core::run::{Failure, InFlight, Lease, LeaseEvent, PlannedReason, RunEvent, StopReason};
use x100_core::thread::{InputKind, ItemBody, NewThreadItem, TurnEnd as Ended};
use x100_core::time::Clock;
use x100_harness::{ConnectionControl, Entry};

use super::{Actor_, How, Turn};
use crate::ctx::{Events, ProjectCtx};
use crate::pack;
use crate::redact;
use crate::route;
use crate::store::blocking;
use crate::tools::Tool;
use crate::turns;

#[derive(Debug, Clone)]
pub(crate) enum Exit {
    Quiet,
    Failed {
        failure: Failure,
        in_flight: InFlight,
        prompt: super::Prompt,
    },
    Stopped {
        why: StopReason,
        in_flight: InFlight,
    },
    HandedOff(PlannedReason),
    Refused,
}

impl Actor_ {
    pub(super) async fn fail(&mut self, failure: Failure) -> Exit {
        self.flush_streams().await;
        let failure = if self.handing_off.is_some() {
            Failure::LastTurnFailed
        } else {
            failure
        };
        let mut failure =
            redact::value(&self.shared.redactor, &failure).unwrap_or(Failure::Error {
                detail: "the connection failed, and how could not be cleared of credential values"
                    .into(),
                provider: None,
            });
        self.say_what_was_cut_off(|text| failure.is_what(text))
            .await;
        if let (Some(why), Some(r)) = (failure.blocks(), &self.grant) {
            if refused_on_a_replaced_login(why, self.login.as_ref()) {
                eprintln!(
                    "x100: connection {} was refused on a login file replaced since it started; the \
                     harness is not blocked, and its agent's next connection reads the current file",
                    self.lease
                );
            } else {
                let (shared, harness, lease) = (Arc::clone(&self.shared), r.harness, self.lease);
                blocking(move || route::block(&shared, harness, why, lease)).await;
            }
        } else if let (
            Failure::Error {
                provider: Some(why),
                ..
            },
            Some(r),
        ) = (&mut failure, &self.grant)
        {
            let shared = Arc::clone(&self.shared);
            match why.clone() {
                ProviderFailure::UsageLimit {
                    said, resets_at, ..
                } => {
                    let of = HarnessModel {
                        harness: r.harness,
                        model: r.model.clone(),
                    };
                    let until =
                        blocking(move || route::limit_reached(&shared, of, said, resets_at)).await;
                    if let (
                        ProviderFailure::UsageLimit {
                            resets_at, backoff, ..
                        },
                        Some((until, held)),
                    ) = (why, until)
                    {
                        *resets_at = Some(until);
                        *backoff = held;
                    }
                }
                why => {
                    let of = HarnessModel {
                        harness: r.harness,
                        model: r.model.clone(),
                    };
                    blocking(move || route::cool_off(&shared, of, why)).await;
                }
            }
        }
        let mid_turn = self.turn.take().is_some();
        let detail = format!("{:?}", without_screen(&failure));
        let mut items = Vec::new();
        if let Some(err_item) = self.build_item(Entry::of(ItemBody::Error {
            detail: detail.clone(),
        })) {
            items.push(err_item);
        }
        if mid_turn
            && let Some(end_item) = self.build_item(Entry::of(ItemBody::TurnEnded {
                how: Ended::Failed { detail },
            }))
        {
            items.push(end_item);
        }
        let tell = (mid_turn && self.handing_off.is_none()).then(|| failure.clone());
        let in_flight = self
            .end(vec![LeaseEvent::Failed(failure.clone())], items, tell)
            .await;
        self.checkpoint_now().await;
        Exit::Failed {
            failure,
            in_flight,
            prompt: self.prompt,
        }
    }

    pub(super) async fn stopped(&mut self, how: How) -> Exit {
        self.flush_streams().await;
        self.say_what_was_cut_off(|_| false).await;
        let mid_turn = self.turn.take().is_some();
        let mut items = Vec::new();
        if mid_turn
            && let Some(end_item) = self.build_item(Entry::of(ItemBody::TurnEnded {
                how: Ended::Interrupted,
            }))
        {
            items.push(end_item);
        }
        let lease = self.lease;
        let event = match how {
            How::Halt => LeaseEvent::Stopped(StopReason::StoppedByBuilder),
            How::TakenBack => LeaseEvent::Stopped(StopReason::AccessTakenBack),
            How::Shutdown => self
                .read(move |s| {
                    s.lease(lease)
                        .and_then(|d| x100_core::run::at_restart(&d.state, d.receipts))
                })
                .await
                .unwrap_or(LeaseEvent::Stopped(StopReason::DaemonRestarted)),
        };
        let in_flight = self.end(vec![event], items, None).await;
        self.checkpoint_now().await;
        match how {
            How::Halt => Exit::Stopped {
                why: StopReason::StoppedByBuilder,
                in_flight,
            },
            How::TakenBack => Exit::Stopped {
                why: StopReason::AccessTakenBack,
                in_flight,
            },
            How::Shutdown => Exit::Quiet,
        }
    }

    pub(super) async fn last_turn(&mut self, control: &ConnectionControl, reason: PlannedReason) {
        let (agent, task) = (self.agent, self.task);
        let task = match task {
            Some(t) => Some(t),
            None => {
                self.read(move |s| s.current_task(agent).map(|t| t.task.id))
                    .await
            }
        };
        self.handing_off = Some((reason, self.ctx.clock.now()));
        self.turn = Some(Turn {
            given: Vec::new(),
            waits_before: 0,
            owed_look_before: false,
            last_text: None,
            prose: Default::default(),
            accepted: false,
            steer_ready: false,
        });
        self.turns += 1;
        self.thread_item(ItemBody::TurnStarted).await;
        let text = pack::last_turn(reason, task);
        self.thread_item(ItemBody::Input {
            kind: InputKind::Delivery,
            text: text.clone(),
            inbox: Vec::new(),
        })
        .await;
        let _ = control.turn(text).await;
    }

    pub(super) fn last_turn_overdue(&self) -> bool {
        let limit = (self.shared.settings)().last_turn_limit;
        self.handing_off
            .is_some_and(|(_, began)| self.ctx.clock.now().since(began) > limit)
    }

    pub(super) async fn last_turn_ended(&mut self, reason: PlannedReason) -> Result<Exit, String> {
        self.turn = None;
        let end_item = self.build_item(Entry::of(ItemBody::TurnEnded {
            how: Ended::Completed,
        }));
        self.shared.desk.close(self.lease).await;
        let (ctx, agent, lease, task) = (Arc::clone(&self.ctx), self.agent, self.lease, self.task);
        blocking(move || {
            let commit = checkpoint(&ctx, agent, (lease.run, task));
            ctx.commit_with_items(|s, _| {
                (
                    turns::last_turn_ended(s, lease, commit),
                    end_item.into_iter().collect(),
                    (),
                )
            })
        })
        .await
        .map_err(|e| format!("the log refused the end of a last turn: {e}"))?;
        Ok(Exit::HandedOff(reason))
    }

    pub(super) async fn end(
        &mut self,
        ending: Vec<LeaseEvent>,
        items: Vec<NewThreadItem>,
        tell: Option<Failure>,
    ) -> InFlight {
        self.flush_streams().await;
        let last = self.shared.desk.close(self.lease).await;
        let in_flight = in_flight(&self.open, last);
        self.open.clear();
        self.reap().await;
        let (ctx, lease, agent, task) = (Arc::clone(&self.ctx), self.lease, self.agent, self.task);
        let ended = blocking(move || {
            ctx.commit_with_items(|s, clock| {
                let told =
                    tell.and_then(|failure| turn_failed(s, clock, agent, lease, task, failure));
                let (steers, notes) = turns::steers_unread(s, clock, lease);
                let mut events: Events = ending
                    .into_iter()
                    .map(|event| (Actor::Daemon, ProjectEvent::Lease { lease, event }))
                    .chain(told)
                    .chain(steers)
                    .collect();
                if let Some(job) = turns::warm_period_job(s, lease) {
                    let cancel = JobEvent::Cancelled { by: Actor::Daemon };
                    events.push((Actor::Daemon, ProjectEvent::Job { job, event: cancel }));
                }
                (events, items.into_iter().chain(notes).collect(), ())
            })
        })
        .await;
        if let Err(e) = ended {
            eprintln!(
                "x100: the end of connection {} is not in the log: {e}",
                self.lease
            );
        }
        in_flight
    }

    pub(super) async fn reap(&mut self) {
        if let Some(control) = self.control.take() {
            control.stop().await;
        }
        self.forget_processes().await;
    }

    pub(super) async fn forget_processes(&self) {
        let (processes, lease) = (Arc::clone(&self.shared.processes), self.lease);
        if let Err(e) = blocking(move || processes.forget(lease)).await {
            eprintln!("x100: could not cross connection {lease}'s process off the list: {e}");
        }
    }

    async fn checkpoint_now(&self) {
        let (ctx, agent, task, run) =
            (Arc::clone(&self.ctx), self.agent, self.task, self.lease.run);
        let done = blocking(move || {
            let Some(commit) = checkpoint(&ctx, agent, (run, task)) else {
                return Ok(());
            };
            ctx.commit(|_, _| (vec![checkpointed(run, commit)], ()))
        })
        .await;
        if let Err(e) = done {
            eprintln!("x100: the checkpoint of {agent} is not in the log: {e}");
        }
    }
}

fn turn_failed(
    s: &ProjectState,
    clock: &dyn Clock,
    agent: AgentId,
    lease: Lease,
    task: Option<TaskId>,
    failure: Failure,
) -> Option<(Actor, ProjectEvent)> {
    let a = s.agent(agent).filter(|a| a.state != AgentState::Retired)?;
    let redoing: Vec<_> = a.inbox.held_by(lease).collect();
    let reflected = redoing.is_empty() || s.hold_a_reflection(agent, &redoing);
    let current = s.current_task(agent).map(|t| t.task.id);
    let task = task.or(current.filter(|t| reflected || s.reflection_of(*t).is_none()));
    let item = InboxItem::TurnFailed {
        task,
        failure,
        redoing,
    };
    Some(crate::settle::deliver(clock, agent, item))
}

pub(crate) fn checkpointed(run: RunId, commit: CommitId) -> (Actor, ProjectEvent) {
    (
        Actor::Daemon,
        ProjectEvent::Run {
            run,
            event: RunEvent::Checkpointed { commit },
        },
    )
}

pub(crate) fn checkpoint_since(
    ctx: &ProjectCtx,
    agent: AgentId,
    work: (RunId, Option<TaskId>),
    since: Option<&CommitId>,
) -> Option<CommitId> {
    let unchanged = since.is_some_and(|since| {
        let git = ctx.git();
        let branched = branched(ctx, work);
        let dir = git
            .as_ref()
            .map(|g| crate::branches::worktree_dir(g, agent, branched));
        git.zip(dir)
            .and_then(|(git, dir)| git.diff_since(&dir, since).ok())
            .is_some_and(|d| d.files.is_empty())
    });
    if unchanged {
        return None;
    }
    checkpoint(ctx, agent, work)
}

fn branched(ctx: &ProjectCtx, (run, task): (RunId, Option<TaskId>)) -> Option<RunId> {
    ctx.store.log.with_state(|s| s.branch_run(run, task))
}

pub(crate) fn checkpoint(
    ctx: &ProjectCtx,
    agent: AgentId,
    work: (RunId, Option<TaskId>),
) -> Option<CommitId> {
    let git = ctx.git()?;
    let branched = branched(ctx, work);
    let dir = crate::branches::worktree_dir(&git, agent, branched);
    if !dir.exists() {
        return None;
    }
    let name = branched.map_or_else(|| agent.to_string(), |r| format!("{agent}-{r}"));
    git.checkpoint(&dir, &name)
        .inspect_err(|e| eprintln!("x100: could not checkpoint {agent}: {e}"))
        .ok()
}

pub(crate) fn save_work(ctx: &ProjectCtx, agent: AgentId, lease: Lease) -> Events {
    let Some(git) = ctx.git() else {
        return Vec::new();
    };
    let found = ctx.store.log.with_state(|s| {
        let d = s.lease(lease)?;
        let run = d.run.branched()?;
        let branch = s
            .runs_branches(run)
            .find(|b| b.worker == agent)
            .map(|b| b.id);
        Some((
            crate::branches::Work {
                run,
                task: d.run.task,
            },
            branch,
        ))
    });
    let Some((work, branch)) = found else {
        return Vec::new();
    };
    crate::branches::commit_run(&git, agent, work, branch, &*ctx.clock)
        .inspect_err(|e| eprintln!("x100: {e}"))
        .ok()
        .flatten()
        .map(crate::branches::recorded)
        .unwrap_or_default()
}

fn in_flight(open: &[super::Open], last: Option<(x100_core::id::ActionId, Tool)>) -> InFlight {
    let Some(call) = open.last() else {
        return InFlight::Nothing;
    };
    match super::daemon_tool(&call.name) {
        Some(tool) => match last {
            Some((action, t)) if t == tool => InFlight::ToolCall { action },
            _ => InFlight::Nothing,
        },
        None => InFlight::Command {
            command: command_of(&call.input),
        },
    }
}

fn command_of(input: &serde_json::Value) -> String {
    const LONGEST: usize = 400;
    let text = match input.get("command") {
        Some(serde_json::Value::String(c)) => c.clone(),
        Some(other) => other.to_string(),
        None => input.to_string(),
    };
    text.chars().take(LONGEST).collect()
}

fn without_screen(failure: &Failure) -> Failure {
    match failure {
        Failure::Error { detail, provider } => Failure::Error {
            detail: detail.lines().next().unwrap_or_default().to_owned(),
            provider: provider.clone(),
        },
        other => other.clone(),
    }
}

fn refused_on_a_replaced_login(why: Blocked, login: Option<&crate::sandbox::ShownLogin>) -> bool {
    why.mended_by_a_key() && login.is_some_and(|l| l.replaced())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_refusal_for_a_key_or_payment_on_a_login_replaced_since_does_not_block() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(".credentials.json");
        std::fs::write(&file, "old").unwrap();
        let shown = crate::sandbox::ShownLogin::now(crate::sandbox::Login {
            harness: x100_core::id::HarnessId::from_u128(1),
            kind: x100_core::harness::HarnessKind::ClaudeCodeTerminal,
            dir: dir.path().to_path_buf(),
            files: &[".credentials.json"],
        });
        let every = [
            Blocked::KeyRefused,
            Blocked::PaymentRefused,
            Blocked::LoginNeeded,
            Blocked::ProgramMissing,
        ];
        for why in every {
            assert!(!refused_on_a_replaced_login(why, Some(&shown)), "{why:?}");
            assert!(!refused_on_a_replaced_login(why, None), "{why:?}");
        }
        std::fs::write(dir.path().join("new"), "signed in again").unwrap();
        std::fs::rename(dir.path().join("new"), &file).unwrap();
        let stale: Vec<Blocked> = every
            .into_iter()
            .filter(|why| refused_on_a_replaced_login(*why, Some(&shown)))
            .collect();
        assert_eq!(stale, [Blocked::KeyRefused, Blocked::PaymentRefused]);
    }
    use x100_core::{id::ActionId, thread::ItemBody};

    #[test]
    fn a_remote_command_and_its_output_are_left_to_its_own_block() {
        let open = [super::super::Open {
            id: "test".into(),
            name: "mcp__x100__remote_run".into(),
            input: json!({}),
            since: x100_core::time::Timestamp::from_millis(0),
        }];
        let scrubbed = |mut item: ItemBody| {
            super::super::scrub_daemon_call(&mut item, &open);
            serde_json::to_string(&item).unwrap()
        };
        let call = scrubbed(ItemBody::ToolCall {
            call: "test".into(),
            name: "mcp__x100__remote_run".into(),
            input: json!({"environment": "mac", "command": "swift test"}),
        });
        assert!(
            call.contains("mac") && !call.contains("swift test"),
            "{call}"
        );
        for reply in [
            json!({"status": "exited", "stdout": "42 passed", "stderr": ""}),
            json!({"operations": [{"status": "exited", "command": "swift test", "output": "42 passed"}]}),
        ] {
            let result = scrubbed(ItemBody::ToolResult {
                call: "test".into(),
                output: reply.to_string(),
                is_error: false,
            });
            assert!(result.contains("exited"), "{result}");
            assert!(!result.contains("42 passed"), "{result}");
            assert!(!result.contains("swift test"), "{result}");
        }
        let refused = scrubbed(ItemBody::ToolResult {
            call: "test".into(),
            output: "the machine was removed".into(),
            is_error: true,
        });
        assert!(refused.contains("the machine was removed"), "{refused}");
    }

    #[test]
    fn harness_environment_tools_are_scrubbed_in_transcripts_and_crash_records() {
        let id = ActionId::from_u128(9);
        for (harness, name) in [
            ("fake", "env_http"),
            ("Claude", "mcp__x100__env_http"),
            ("Codex", "mcp__x100__env_http"),
            ("Antigravity", "mcp_x100_env_http"),
        ] {
            let input = json!({"body":{"note":"private argument"}});
            let mut item = ItemBody::ToolCall {
                call: "test".into(),
                name: name.into(),
                input: input.clone(),
            };
            super::super::scrub_daemon_call(&mut item, &[]);
            assert!(
                !serde_json::to_string(&item)
                    .unwrap()
                    .contains("private argument"),
                "{harness}"
            );
            let open = [super::super::Open {
                id: "test".into(),
                name: name.into(),
                input,
                since: x100_core::time::Timestamp::from_millis(0),
            }];
            assert_eq!(
                in_flight(&open, Some((id, Tool::EnvHttp))),
                InFlight::ToolCall { action: id },
                "{harness}"
            );
            assert_eq!(in_flight(&open, None), InFlight::Nothing, "{harness}");
        }
    }
}
