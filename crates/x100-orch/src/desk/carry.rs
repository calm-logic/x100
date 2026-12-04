//! Carrying out a call the desk admitted: fenced on the log under the project's writer lock, put
//! to the gate, planned, and carried out with the git and sandbox work its plan names.

use std::sync::Arc;

use x100_core::action::{Action, Decision, Request};
use x100_core::driver::Purpose;
use x100_core::event::ProjectEvent;
use x100_core::id::{ActionId, DriverId};
use x100_core::settings::DaemonSettings;
use x100_core::task::TaskEvent;
use x100_core::tool::{AgentOutcome, ToolCall};
use x100_gate::Ruling;
use x100_integrations::Integrations;
use x100_vault::Requester;

use super::fence;
use crate::ctx::{Events, ProjectCtx, Writer, git_of};
use crate::gate;
use crate::ids::new_id;
use crate::sandbox::Sandboxes;
use crate::settle::deliver;
use crate::tools::{self, Ctx, END_THE_TURN, ON_MAIN, SET_UP, SET_UP_IMPORTED, SET_UP_READY, Tool};
use crate::{Shared, branches};

/// Why a call came to nothing: its caller may not act, or the call itself was refused, which the
/// log records.
pub(super) enum Outcome {
    Fenced(String),
    Refused(String),
}

/// How a carried-out call answers: at once, or once its async work outside the project's lock
/// is done.
pub(super) enum Done {
    Reply(String),
    Recording(Box<crate::evidence::Pending>),
    RemoteRepo(Box<crate::integrate::PendingRemoteRepo>),
    UpsertHomebox(Box<crate::integrate::PendingUpsertHomebox>),
    ClassifyBatch(Box<crate::triage::PendingClassifyBatch>),
}

/// What carrying out a call may use besides the project.
pub(super) struct Using {
    pub sandboxes: Option<Arc<Sandboxes>>,
    pub integrations: Option<Arc<Integrations>>,
    pub settings: DaemonSettings,
    pub homebox: crate::integrate::Prefetched,
    pub shared: Option<Arc<Shared>>,
    pub recorder: Option<Arc<dyn x100_recorder::Record>>,
    /// What no grant may show besides credentials.
    pub private: crate::access::Private,
    /// For `comment`: whether the decision model judged the comment as FYI-only.
    pub suppress_comment_wake: bool,
}

/// The call's action, once it is in the log, and how the call ended.
pub(super) fn carry_out(
    ctx: &Arc<ProjectCtx>,
    using: &Using,
    driver: DriverId,
    call: ToolCall,
) -> (Option<ActionId>, Result<Done, Outcome>) {
    // Fenced under the lock, so the driver cannot end between the check and the append.
    let w = ctx.writer();
    let agent = match w.read(|s| fence(s, driver)) {
        Ok(agent) => agent,
        Err(why) => return (None, Err(Outcome::Fenced(why))),
    };
    let action = Action {
        id: new_id(w.clock(), ActionId::new),
        agent,
        request: Request::Tool { driver, call },
    };
    let ruling = w.read(|s| gate::rule(s, &action));
    let planned = plan(ctx, &w, using, &action);
    // A call the tools refuse is refused whatever the gate says, so the builder is never asked
    // about what would not be done. It reaches the plan, which is what allowed means here.
    let done = if let Err(refusal) = planned {
        let allowed = Ruling::Allow(ruling.classification().clone());
        refuse(
            &w,
            gate::proposed(&action, &allowed),
            action.id,
            refusal,
            None,
        )
        .map(Done::Reply)
    } else if ruling.is_held() {
        let head = gate::proposed(&action, &ruling);
        append(&w, head).map(|()| {
            let words = gate::held_words(
                action.id,
                &ruling.classification().why,
                gate::on_approve(&action.request),
            );
            Done::Reply(serde_json::json!({ "held": action.id, "message": words }).to_string())
        })
    } else {
        let head = gate::proposed(&action, &ruling);
        execute(ctx, &w, using, &action, head, planned, false)
    };
    (Some(action.id), done)
}

/// The tool call's plan on the state as it is now.
pub(super) fn plan(
    ctx: &ProjectCtx,
    w: &Writer,
    using: &Using,
    action: &Action,
) -> Result<tools::Plan, String> {
    let Request::Tool { driver, call } = &action.request else {
        unreachable!("only a tool call is planned by the desk")
    };
    let file_stored = match call {
        ToolCall::AddFile { hash, .. } => ctx.store.files.contains(hash).unwrap_or(false),
        _ => true,
    };
    // A report's work that changed pages needs a recording; the pages are read before the plan.
    let pages = match call {
        ToolCall::Report {
            task,
            outcome: AgentOutcome::Completed,
            ..
        }
        | ToolCall::Comment {
            on: x100_core::comment::Target::Task(task),
            request_review: true,
            ..
        } => match w.read(git_of) {
            Some(git) => branches::pages(&git, action.agent, Some(*task))?,
            None => Vec::new(),
        },
        _ => Vec::new(),
    };
    // A deploy ships main, so work of the caller's that is not on main yet would not go out.
    let unmerged = match call {
        ToolCall::Deploy { .. } => w
            .read(git_of)
            .map(|git| branches::unmerged(&git, action.agent))
            .transpose()?
            .unwrap_or(false),
        _ => false,
    };
    // Where a requested path leads now, looked at again on Approve, since it could have moved.
    let found = match call {
        ToolCall::RequestAccess { path, .. } => {
            let private = w.read(|s| using.private.with_project(s));
            Some(crate::access::look(path, &private))
        }
        _ => None,
    };
    // The bytes of a file `read_file` reads, from this project's own store.
    let file_read = match call {
        ToolCall::ReadFile { file } => w
            .read(|s| s.file(*file).map(|f| f.file.clone()))
            .filter(|f| tools::unreadable(f).is_none())
            .map(|f| ctx.store.files.read(&f.hash).map_err(|e| e.to_string())),
        _ => None,
    };
    // The merge request a reviewer reads, from the repository: the sandbox shows no other
    // agent's branch by name.
    let merge_request = match call {
        ToolCall::ReadMergeRequest { task, page, file } => Some(
            w.read(|s| {
                let git = git_of(s).ok_or("the project has no code directory yet")?;
                tools::merge_request::target(s, *task).map(|t| (git, t))
            })
            .and_then(|(git, (branch, reported))| {
                tools::merge_request::fetch(
                    &git,
                    &branch,
                    reported,
                    page.unwrap_or(0),
                    file.as_deref(),
                )
            }),
        ),
        _ => None,
    };
    let daemon = using.shared.as_ref().map(|s| s.daemon.state());
    let (clock, dice) = (w.clock(), w.dice());
    w.read(|s| {
        let ctx = Ctx {
            project_id: Some(ctx.id),
            agent: action.agent,
            driver: Some(*driver),
            action: action.id,
            now: clock.now(),
            settings: &using.settings,
            clock,
            dice,
            file_stored,
            homebox: using.homebox.as_ref(),
            unmerged,
            pages: &pages,
            found: found.as_ref(),
            file_read: file_read.as_ref(),
            merge_request: merge_request.as_ref(),
            daemon: daemon.as_ref(),
            suppress_comment_wake: using.suppress_comment_wake,
        };
        tools::plan(s, &ctx, call)
    })
}

/// Carries out a tool call the gate allowed or the builder approved, by its plan on the state as
/// it is now: does the git and sandbox work the plan names, and appends `head` with what happened,
/// ending the action. With `tell`, the agent is also given the builder's approval with the
/// call's reply, or why it failed, in the append that ends the action.
pub(super) fn execute(
    ctx: &Arc<ProjectCtx>,
    w: &Writer,
    using: &Using,
    action: &Action,
    mut head: Events,
    planned: Result<tools::Plan, String>,
    tell: bool,
) -> Result<Done, Outcome> {
    let Request::Tool { driver, call } = &action.request else {
        unreachable!("only a tool call is carried out by the desk")
    };
    let (agent, driver) = (action.agent, *driver);
    let clock = w.clock();
    let told = |result: Result<&str, &str>| {
        tell.then(|| {
            let result = match result {
                Ok(reply) => reply.to_owned(),
                Err(why) => format!("It could not be carried out: {why}"),
            };
            deliver(
                clock,
                agent,
                x100_gate::tell_agent(action.id, Decision::Approved, Some(result)),
            )
        })
    };
    let fail = |head: Events, refusal: String| {
        let tell = told(Err(&refusal));
        refuse(w, head, action.id, refusal, tell).map(Done::Reply)
    };
    let mut plan = match planned {
        Ok(plan) => plan,
        Err(refusal) => return fail(head, refusal),
    };
    if let Some(job) = plan.record {
        // The action stays open while the recording is made, outside the lock.
        append(w, head)?;
        return Ok(Done::Recording(Box::new(crate::evidence::Pending {
            action: action.clone(),
            job,
            tell,
        })));
    }
    if let Some(job) = plan.remote_repo {
        if using.integrations.is_none() {
            return fail(head, "this daemon has no integrations".into());
        }
        append(w, head)?;
        return Ok(Done::RemoteRepo(Box::new(
            crate::integrate::PendingRemoteRepo {
                action: action.clone(),
                job,
                tell,
            },
        )));
    }
    if let Some(job) = plan.upsert_homebox {
        if using.integrations.is_none() {
            return fail(head, "this daemon has no integrations".into());
        }
        append(w, head)?;
        return Ok(Done::UpsertHomebox(Box::new(
            crate::integrate::PendingUpsertHomebox {
                action: action.clone(),
                job,
                tell,
            },
        )));
    }
    if let Some(job) = plan.classify_batch {
        if using.shared.is_none() {
            return fail(head, "this daemon cannot reach a decision model".into());
        }
        append(w, head)?;
        return Ok(Done::ClassifyBatch(Box::new(
            crate::triage::PendingClassifyBatch {
                action: action.clone(),
                job,
                tell,
            },
        )));
    }
    let driver_task = w.read(|s| s.driver(driver).and_then(|d| d.driver.task));
    let git = w.read(git_of);
    let mut commit_events: Events = Vec::new();
    for commit_agent in &plan.commit {
        if let Some(g) = git.as_ref() {
            if *commit_agent == agent
                && let Some(t) = driver_task
                && g.task_worktree_path(agent, t).exists()
            {
                // The agent's own branch for the task: one handed on has its holder's too.
                let branch_id =
                    w.read(|s| s.task_branches(t).find(|b| b.worker == agent).map(|b| b.id));
                match branches::commit_task(g, *commit_agent, t, branch_id, clock) {
                    Ok(Some(rec)) => {
                        if let Some(bid) = branch_id {
                            commit_events.push((
                                x100_core::party::Actor::Daemon,
                                ProjectEvent::BranchUpdated {
                                    branch: bid,
                                    head: rec.hash.clone(),
                                    status: None,
                                },
                            ));
                        }
                        commit_events.push((
                            x100_core::party::Actor::Agent(*commit_agent),
                            ProjectEvent::CommitRecorded(rec),
                        ));
                    }
                    Ok(None) => {}
                    Err(e) => return fail(head, e),
                }
            } else if !w.read(|s| branches::hands_out(s, *commit_agent))
                && let Err(e) = branches::commit(g, *commit_agent)
            {
                return fail(head, e);
            }
        }
    }
    if let Some(g) = git.as_ref() {
        summarize_reports(g, agent, &mut plan.events);
    }
    let mut reply_override = None;
    let mut carried_events = Vec::new();
    if let Some(process) = &plan.process {
        let requester = Requester {
            project: ctx.id,
            agent,
            driver,
            purpose: Purpose::Work,
        };
        match crate::workdir::carry_out_process(
            ctx,
            using.sandboxes.as_ref(),
            requester,
            driver_task,
            process,
            &using.settings,
        ) {
            Ok(carried) => {
                reply_override = carried.reply;
                carried_events = carried.events;
            }
            Err(e) => return fail(head, e),
        }
    }
    if let Some(memory) = &plan.memory {
        let Some(code_dir) = w.read(|s| s.project().and_then(|p| p.code_dir.clone())) else {
            return fail(
                head,
                "the project has no code directory to keep memory in".into(),
            );
        };
        match crate::recall::run(&ctx.store, &code_dir, agent, memory, clock.now()) {
            Ok(done) => {
                reply_override = Some(done.reply);
                carried_events = done.events;
            }
            Err(e) => return fail(head, e),
        }
    }
    if let Some(job) = plan.deploy {
        let Some(integrations) = using.integrations.clone() else {
            return fail(head, "this daemon has no integrations".into());
        };
        // The action stays open until the deploy is done; then it ends, and the agent is told.
        append(w, head)?;
        let reply = crate::integrate::started(action);
        crate::integrate::start(
            Arc::clone(ctx),
            integrations,
            using.settings.clone(),
            action.clone(),
            job,
            tell,
        );
        return Ok(Done::Reply(reply));
    }
    if let Some(trial) = &plan.trial {
        let Some(shared) = using.shared.clone() else {
            return fail(head, "this daemon has no lab".into());
        };
        let proposed = match crate::lab::propose(ctx, w, trial, agent) {
            Ok(p) => p,
            Err(e) => return fail(head, e),
        };
        head.extend(proposed.events);
        let reply = proposed.reply;
        match proposed.trial {
            // The action stays open until the trial is done; then it ends, and the agent is told.
            Some(trial) => {
                append(w, head)?;
                crate::lab::start(shared, Arc::clone(ctx), action.clone(), trial, tell);
            }
            None => {
                head.push(gate::finished(action.id, None));
                head.extend(told(Ok(&reply)));
                append(w, head)?;
            }
        }
        return Ok(Done::Reply(reply));
    }
    if let Some(reply) = plan.reply {
        reply_override = Some(reply);
    }
    let mut events = commit_events;
    events.extend(plan.events);
    events.extend(
        carried_events
            .into_iter()
            .map(|e| (x100_core::party::Actor::Agent(agent), e)),
    );
    if let Some(new) = &plan.code_dir {
        match crate::workdir::make_code_dir(new) {
            Ok(dir) => events.insert(0, (x100_core::party::Actor::Agent(agent), dir)),
            Err(e) => return fail(head, e),
        }
    }
    let mut own: Vec<ProjectEvent> = events.iter().map(|(_, e)| e.clone()).collect();
    head.extend(events);
    let reply = match plan.merge {
        None => {
            let reply = reply_override.unwrap_or_else(|| answer(call, &own));
            head.push(gate::finished(action.id, None));
            head.extend(told(Ok(&reply)));
            append(w, head)?;
            reply
        }
        Some(merge) => {
            // The accept is in the log first, so the task is Promoting while its merge is made
            // ready, checked and landed or held, each step appended as it is made.
            append(w, head)?;
            let (merged, next) =
                crate::merging::advance(ctx, w, merge.task, crate::merging::Tell::InReply);
            let landed_main = merged.iter().any(|(_, e)| {
                matches!(
                    e,
                    ProjectEvent::Task {
                        event: TaskEvent::Merged { .. },
                        ..
                    }
                )
            });
            own.extend(merged.into_iter().map(|(_, e)| e));
            if landed_main {
                crate::integrate::spawn_auto_push(
                    Arc::clone(ctx),
                    using.integrations.clone(),
                    using.settings.clone(),
                );
            }
            let checking = match next {
                crate::merging::Next::Check(job) => {
                    match using.shared.clone() {
                        Some(shared) => crate::check::spawn(shared, Arc::clone(ctx), job),
                        None => eprintln!("x100: task {}'s check cannot run here", merge.task),
                    }
                    true
                }
                crate::merging::Next::Rest => false,
            };
            let mut reply = reply_override.unwrap_or_else(|| answer(call, &own));
            if checking {
                reply = with_note(&reply, CHECKING);
            }
            let mut tail = vec![gate::finished(action.id, None)];
            tail.extend(told(Ok(&reply)));
            append(w, tail)?;
            reply
        }
    };
    if let (ToolCall::WriteSpec { spec, body, .. }, Some(git)) = (call, &git) {
        crate::workdir::write_spec_file(git, *spec, body);
    }
    // The comment that asked for it is in the log first, so it waits for the next turn.
    if let Some(agent) = plan.interrupt {
        ctx.interrupt(
            agent,
            match call {
                ToolCall::CancelTask { task, .. } => Some(*task),
                _ => None,
            },
        );
    }
    Ok(Done::Reply(reply))
}

/// Told to an agent whose accept made a merge the project's check command must pass first, which
/// takes time: it hears in its inbox once it has, and waits for that before it reports.
const CHECKING: &str = "The project's check command runs on the landing before it reaches main; \
     you are told in your inbox when it has passed and the work is on main, or why not. Main does \
     not have this work until then: to report on it, first `wait` until your inbox says so.";

/// `reply` with `note` added, as a field of its JSON or a line after it.
fn with_note(reply: &str, note: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(reply) {
        Ok(serde_json::Value::Object(mut m)) => {
            m.insert("merge".into(), note.into());
            serde_json::Value::Object(m).to_string()
        }
        _ => format!("{reply}\n{note}"),
    }
}

/// The reply to a call that was carried out. After `wait` or `report`, or the call that sets the
/// project up, it also tells the model its part in the turn is over, which the start pack's record
/// of the call leaves out.
fn answer(call: &ToolCall, events: &[ProjectEvent]) -> String {
    let reply = tools::reply(call, events);
    let ends_report = matches!(
        call,
        ToolCall::Report { .. }
            | ToolCall::Comment {
                request_review: true,
                ..
            }
    );
    let on_main = ends_report
        && events.iter().any(|e| {
            matches!(
                e,
                ProjectEvent::Task {
                    event: TaskEvent::Merged { .. },
                    ..
                }
            )
        });
    let next = if events.iter().any(|e| matches!(e, ProjectEvent::SetUp(_))) {
        if events
            .iter()
            .any(|e| matches!(e, ProjectEvent::TaskOpened { .. }))
        {
            SET_UP
        } else if events
            .iter()
            .any(|e| matches!(e, ProjectEvent::ProjectInitialized))
        {
            SET_UP_READY
        } else {
            SET_UP_IMPORTED
        }
    } else if on_main {
        ON_MAIN
    } else if Tool::of(call).ends_turn() || ends_report {
        END_THE_TURN
    } else {
        return reply;
    };
    match serde_json::from_str::<serde_json::Value>(&reply) {
        Ok(serde_json::Value::Object(mut m)) => {
            m.insert("next".into(), next.into());
            serde_json::Value::Object(m).to_string()
        }
        _ => format!("{reply}\n{next}"),
    }
}

fn refuse(
    w: &Writer,
    mut head: Events,
    action: ActionId,
    refusal: String,
    tell: Option<(x100_core::party::Actor, ProjectEvent)>,
) -> Result<String, Outcome> {
    head.push(gate::finished(action, Some(refusal.clone())));
    head.extend(tell);
    append(w, head)?;
    Err(Outcome::Refused(refusal))
}

fn append(w: &Writer, events: Events) -> Result<(), Outcome> {
    w.append(events)
        .map(drop)
        .map_err(|e| Outcome::Refused(format!("the log refused this call: {e}")))
}

/// Puts on each completed report in `events` by `agent` its merge request as the repository has
/// it now that the report's commit is made, so its reviewer starts from the work. A summary that
/// cannot be read is left out, and the reviewer reads the work with `read_merge_request`.
fn summarize_reports(git: &x100_store::Git, agent: x100_core::id::AgentId, events: &mut Events) {
    for (by, event) in events.iter_mut() {
        let ProjectEvent::Task {
            task,
            event: TaskEvent::Reported(report),
        } = event
        else {
            continue;
        };
        if *by != x100_core::party::Actor::Agent(agent)
            || report.outcome != x100_core::task::Outcome::Completed
        {
            continue;
        }
        match branches::change_of(git, agent, *task) {
            Ok(change) => report.change = change.map(Box::new),
            Err(e) => eprintln!("x100: the merge request of {task} was not summarized: {e}"),
        }
    }
}
