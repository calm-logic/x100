use std::sync::Arc;

use x100_core::action::{Action, Decision, Request};
use x100_core::event::ProjectEvent;
use x100_core::id::ActionId;
use x100_core::run::{Lease, RunPurpose};
use x100_core::settings::DaemonSettings;
use x100_core::task::TaskEvent;
use x100_core::tool::{AgentOutcome, TaskOp, ToolCall};
use x100_gate::Ruling;
use x100_integrations::Integrations;
use x100_vault::Requester;

use super::fence;
use crate::ctx::{Events, ProjectCtx, Writer, git_of};
use crate::gate;
use crate::ids::new_id;
use crate::sandbox::Sandboxes;
use crate::settle::deliver;
use crate::tools::{self, Ctx, ON_MAIN, STOP_HERE, THE_BUILDER_HAS_IT, Tool};
use crate::{Shared, branches};

pub(super) enum Outcome {
    Fenced(String),
    Refused(String),
}

pub(super) enum Done {
    Reply(String),
    Recording(Box<crate::evidence::Pending>),
    RemoteRepo(Box<crate::integrate::PendingRemoteRepo>),
    UpsertHomebox(Box<crate::integrate::PendingUpsertHomebox>),
    ClassifyBatch(Box<crate::triage::PendingClassifyBatch>),
    Outside(Box<super::elsewhere::PendingMessage>),
}

pub(super) struct Using {
    pub redactor: x100_vault::Redactor,
    pub sandboxes: Option<Arc<Sandboxes>>,
    pub integrations: Option<Arc<Integrations>>,
    pub settings: DaemonSettings,
    pub homebox: crate::integrate::Prefetched,
    pub shared: Option<Arc<Shared>>,
    pub recorder: Option<Arc<dyn x100_recorder::Record>>,
    pub private: crate::access::Private,
    pub suppress_comment_wake: bool,
    pub goes_to: Option<String>,
}

pub(super) fn carry_out(
    ctx: &Arc<ProjectCtx>,
    using: &Using,
    lease: Lease,
    call: ToolCall,
) -> (Option<ActionId>, Result<Done, Outcome>) {
    let w = ctx.writer();
    let agent = match w.read(|s| fence(s, lease)) {
        Ok(agent) => agent,
        Err(why) => return (None, Err(Outcome::Fenced(why))),
    };
    let action = Action {
        id: new_id(w.clock(), ActionId::new),
        agent,
        request: Request::Tool { lease, call },
    };
    let ruling = match (w.read(|s| gate::rule(s, &action)), &using.goes_to) {
        (Ruling::Hold(mut rated), Some(to)) => {
            rated.why = format!("{} It goes to {to}.", rated.why);
            Ruling::Hold(rated)
        }
        (ruling, _) => ruling,
    };
    let planned = plan(ctx, &w, using, &action);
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

pub(super) fn plan(
    ctx: &ProjectCtx,
    w: &Writer,
    using: &Using,
    action: &Action,
) -> Result<tools::Plan, String> {
    let Request::Tool { lease, call } = &action.request else {
        unreachable!("only a tool call is planned by the desk")
    };
    let file_stored = match call {
        ToolCall::AddFile { hash, .. } => ctx.store.files.contains(hash).unwrap_or(false),
        _ => true,
    };
    let pages = match call {
        ToolCall::Report {
            task,
            outcome: AgentOutcome::Completed,
            ..
        } => match w.read(git_of) {
            Some(git) => {
                let run = w.read(|s| {
                    s.lease(*lease)
                        .and_then(|d| d.run.branched())
                        .or_else(|| s.task_run(action.agent, *task)?.run.branched())
                });
                branches::pages(&git, action.agent, run)?
            }
            None => Vec::new(),
        },
        _ => Vec::new(),
    };
    let unmerged = match call {
        ToolCall::Deploy { .. } => w
            .read(git_of)
            .map(|git| branches::unmerged(&git, action.agent))
            .transpose()?
            .unwrap_or(false),
        _ => false,
    };
    let found = match call {
        ToolCall::RequestAccess { path, .. } => {
            let private = w.read(|s| using.private.with_project(s));
            Some(crate::access::look(path, &private))
        }
        _ => None,
    };
    let file_read = match call {
        ToolCall::ReadFile { file } => w
            .read(|s| s.file(*file).map(|f| f.file.clone()))
            .filter(|f| tools::unreadable(f).is_none())
            .map(|f| ctx.store.files.read(&f.hash).map_err(|e| e.to_string())),
        _ => None,
    };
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
    let at_the_top = matches!(call, ToolCall::Task(TaskOp::Raise { parent: None, specs, .. }) if specs.is_empty());
    let links = linked(call)
        .map(<[_]>::to_vec)
        .or_else(|| w.read(|s| reported(s, call)))
        .or_else(|| at_the_top.then(Vec::new));
    let spec_texts = links.map(|links| {
        w.read(|s| {
            let git = git_of(s).ok_or("the project has no code directory yet")?;
            let dir = s
                .project()
                .filter(|p| p.settings.specs)
                .map(|p| p.settings.spec_dir.clone());
            Ok::<_, String>((git, s.lease(*lease).and_then(|l| l.run.branched()), dir))
        })
        .and_then(|(git, run, dir)| {
            let branch = crate::specs::caller_branch(&git, action.agent, run);
            let mut texts = crate::specs::fetch(&git, Some(branch.clone()), &links)?;
            if let Some(dir) = dir.filter(|_| at_the_top) {
                texts.on_record = crate::specs::on_record(&git, &branch, &dir)?;
            }
            Ok(texts)
        })
    });
    let daemon = using.shared.as_ref().map(|s| s.daemon.state());
    let installed = match call {
        ToolCall::Delegate { .. } => using.shared.as_ref().map(|s| s.installed()),
        _ => None,
    };
    let clock = w.clock();
    w.read(|s| {
        let ctx = Ctx {
            project_id: Some(ctx.id),
            agent: action.agent,
            lease: Some(*lease),
            action: action.id,
            now: clock.now(),
            settings: &using.settings,
            clock,
            file_stored,
            homebox: using.homebox.as_ref(),
            unmerged,
            pages: &pages,
            found: found.as_ref(),
            file_read: file_read.as_ref(),
            merge_request: merge_request.as_ref(),
            spec_texts: spec_texts.as_ref(),
            daemon: daemon.as_ref(),
            installed: installed.as_ref(),
            suppress_comment_wake: using.suppress_comment_wake,
        };
        tools::plan(s, &ctx, call)
    })
}

fn reported(
    s: &x100_core::fold::ProjectState,
    call: &ToolCall,
) -> Option<Vec<x100_core::spec::SpecLink>> {
    let ToolCall::Report { task, .. } = call else {
        return None;
    };
    let links = s.shown_specs(s.task(*task)?).to_vec();
    (!links.is_empty()).then_some(links)
}

fn linked(call: &ToolCall) -> Option<&[x100_core::spec::SpecLink]> {
    let links = match call {
        ToolCall::Task(TaskOp::Raise { specs, .. }) => specs.as_slice(),
        ToolCall::Task(TaskOp::Update {
            specs: Some(specs), ..
        }) => specs.as_slice(),
        ToolCall::Delegate {
            task: x100_core::tool::Delegated::New { specs, .. },
            ..
        } => specs.as_slice(),
        _ => return None,
    };
    (!links.is_empty()).then_some(links)
}

pub(super) fn execute(
    ctx: &Arc<ProjectCtx>,
    w: &Writer,
    using: &Using,
    action: &Action,
    mut head: Events,
    planned: Result<tools::Plan, String>,
    tell: bool,
) -> Result<Done, Outcome> {
    let Request::Tool { lease, call } = &action.request else {
        unreachable!("only a tool call is carried out by the desk")
    };
    let (agent, lease) = (action.agent, *lease);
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
    if let Some(sending) = plan.outside {
        append(w, head)?;
        return Ok(Done::Outside(Box::new(super::elsewhere::PendingMessage {
            action: action.clone(),
            sending,
            tell,
        })));
    }
    let lease_task = w.read(|s| s.lease(lease).and_then(|d| d.run.task));
    let lease_work = w.read(|s| {
        s.lease(lease).and_then(|d| {
            Some(branches::Work {
                run: d.run.branched()?,
                task: d.run.task,
            })
        })
    });
    let git = w.read(git_of);
    let mut commit_events: Events = Vec::new();
    for commit_agent in &plan.commit {
        if let Some(g) = git.as_ref() {
            if *commit_agent == agent
                && let Some(work) = lease_work
                && g.run_worktree_path(agent, work.run).exists()
            {
                let branch_id = w.read(|s| {
                    s.runs_branches(work.run)
                        .find(|b| b.worker == agent)
                        .map(|b| b.id)
                });
                match branches::commit_run(g, *commit_agent, work, branch_id, clock) {
                    Ok(rec) => {
                        commit_events.extend(rec.map(branches::recorded).unwrap_or_default())
                    }
                    Err(e) => return fail(head, e),
                }
            } else if !w.read(|s| s.is_lead(*commit_agent))
                && let Err(e) = branches::commit(g, *commit_agent)
            {
                return fail(head, e);
            }
        }
    }
    if let Some(g) = git.as_ref() {
        summarize_reports(g, agent, lease_work.map(|w| w.run), &mut plan.events);
    }
    let mut opened = Vec::new();
    if let Some(landing) = &plan.land.take() {
        let Some(g) = git.as_ref() else {
            return fail(head, "the project has no code directory yet".into());
        };
        let change = match branches::land_own(g, agent, landing) {
            Ok(change) => change,
            Err(e) => return fail(head, e),
        };
        let mut first = std::mem::take(&mut head);
        let mut own = landing.opened.clone();
        own.push((
            x100_core::party::Actor::Daemon,
            w.read(|s| branches::landing_opened(s, agent, landing, &change, clock)),
        ));
        opened = own.iter().map(|(_, e)| e.clone()).collect();
        first.extend(own);
        append(w, first)?;
        (plan.events, plan.merge) =
            w.read(|s| tools::land::reported(s, clock, agent, landing, change));
    }
    let mut reply_override = None;
    let mut carried_events = Vec::new();
    if let Some(process) = &plan.process {
        let requester = Requester {
            project: ctx.id,
            agent,
            lease,
            purpose: RunPurpose::Work,
        };
        match crate::workdir::carry_out_process(
            ctx,
            using.sandboxes.as_ref(),
            requester,
            lease_task,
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
    if let Some(query) = &plan.thread {
        let reader = w.read(|s| x100_store::thread_search::Reader::of_run(s, agent, lease.run));
        match ctx
            .store
            .search_threads(reader, query, |s| using.redactor.redact_str(s))
        {
            Ok(result) => reply_override = Some(serde_json::json!(result).to_string()),
            Err(e) => return fail(head, e.to_string()),
        }
    }
    if let Some(recall) = &plan.recall {
        let placing = using
            .sandboxes
            .as_ref()
            .map(|s| s.placing())
            .unwrap_or_default();
        match crate::recall::run(&ctx.store, &ctx.data_dir, placing, agent, recall) {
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
    if let Some(reply) = plan.reply {
        reply_override = Some(match plan.task_read {
            None => reply,
            Some(task_id) => {
                let reader =
                    w.read(|s| x100_store::thread_search::Reader::of_run(s, agent, lease.run));
                match ctx.store.authorized_task_runs(reader, task_id) {
                    Ok(runs) => with_runs(reply, &runs),
                    Err(e) => return fail(head, e.to_string()),
                }
            }
        });
    }
    let mut events = commit_events;
    events.extend(plan.events);
    events.extend(
        carried_events
            .into_iter()
            .map(|e| (x100_core::party::Actor::Agent(agent), e)),
    );
    let to_builder = w.read(|s| s.is_lead(agent) && !reports_a_reflection(s, call));
    let mut own = opened;
    own.extend(events.iter().map(|(_, e)| e.clone()));
    head.extend(events);
    let reply = match plan.merge {
        None => {
            let reply = reply_override.unwrap_or_else(|| answer(call, &own, to_builder));
            head.push(gate::finished(action.id, None));
            head.extend(told(Ok(&reply)));
            append(w, head)?;
            reply
        }
        Some(merge) => {
            append(w, head)?;
            let (merged, next) =
                crate::merging::advance(ctx, w, merge.key(), crate::merging::Tell::InReply);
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
                        None => eprintln!("x100: the check of {} cannot run here", merge.key()),
                    }
                    true
                }
                crate::merging::Next::Rest => false,
            };
            let mut reply = reply_override.unwrap_or_else(|| answer(call, &own, to_builder));
            if checking {
                let note = match call {
                    ToolCall::Review { .. } => CHECKING_REVIEWED,
                    _ => CHECKING,
                };
                reply = with_note(&reply, note);
            }
            let mut tail = vec![gate::finished(action.id, None)];
            tail.extend(told(Ok(&reply)));
            append(w, tail)?;
            reply
        }
    };
    if let Some(agent) = plan.interrupt {
        ctx.interrupt(
            agent,
            match call {
                ToolCall::Task(TaskOp::Cancel { task, .. }) => Some(*task),
                _ => None,
            },
        );
    }
    Ok(Done::Reply(reply))
}

const CHECKING: &str = "The project's check command runs on the landing before it reaches main; \
     you are told in your inbox when it has passed and the work is on main, or why not. Main does \
     not have this work until then: to report on it, first `wait` until your inbox says so.";

const CHECKING_REVIEWED: &str = "The project's check command runs on the landing before it \
     reaches main: the delegator hears your verdict once it lands, and if the check fails the \
     task goes back to its author. Your review is done: stop here.";

fn with_note(reply: &str, note: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(reply) {
        Ok(serde_json::Value::Object(mut m)) => {
            m.insert("merge".into(), note.into());
            serde_json::Value::Object(m).to_string()
        }
        _ => format!("{reply}\n{note}"),
    }
}

fn reports_a_reflection(s: &x100_core::fold::ProjectState, call: &ToolCall) -> bool {
    matches!(call, ToolCall::Report { task, .. } if s.reflection_of(*task).is_some())
}

const FINAL_REVIEW_RUNS: &str = "Your report is in. A fresh agent now gives the finished whole its \
     final review, so the work is not done yet and the builder has not been told it is. If they \
     wrote to you and have no answer yet, answer in a few words that a last check is running. \
     Otherwise write nothing. Then stop: the verdict reaches your inbox.";

const DELIVERED: &str = "The work is done, and the builder has your summary: it is your message to \
     them, so do not say it again. Write to them only if a message of theirs still has no answer. \
     A fresh agent now reviews what you delivered. If it finds faults, they come to you as one list \
     on a task of their own. Then stop: you are woken when something reaches your inbox.";

fn opens_a_review(event: &ProjectEvent) -> bool {
    matches!(event, ProjectEvent::RunOpened(r) if r.purpose == x100_core::run::RunPurpose::Review)
}

fn answer(call: &ToolCall, events: &[ProjectEvent], to_builder: bool) -> String {
    let reply = tools::reply(call, events);
    let reports = matches!(call, ToolCall::Report { .. });
    let on_main = reports
        && events.iter().any(|e| {
            matches!(
                e,
                ProjectEvent::Task {
                    event: TaskEvent::Merged { .. },
                    ..
                }
            )
        });
    let delivered = events.iter().any(|e| {
        matches!(
            e,
            ProjectEvent::TaskOpened {
                opening: x100_core::task::Opening::ReviewOf { .. },
                ..
            }
        )
    });
    let next = if matches!(call, ToolCall::Ask { .. }) {
        "The builder can see the question and its choices. Do not repeat it in prose. If you need the answer to continue, wait for the reply before writing again.".to_owned()
    } else if reports && to_builder && delivered {
        [ON_MAIN, DELIVERED].join(" ")
    } else if reports && to_builder && events.iter().any(opens_a_review) {
        FINAL_REVIEW_RUNS.to_owned()
    } else if reports && to_builder {
        let then = on_main.then_some(ON_MAIN);
        then.into_iter()
            .chain([THE_BUILDER_HAS_IT])
            .collect::<Vec<_>>()
            .join(" ")
    } else if Tool::of(call).stops() || reports {
        STOP_HERE.to_owned()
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

fn summarize_reports(
    git: &x100_store::Git,
    agent: x100_core::id::AgentId,
    run: Option<x100_core::id::RunId>,
    events: &mut Events,
) {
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
        let Some(run) = run else { continue };
        match branches::change_of(git, agent, run) {
            Ok(change) => report.change = change.map(Box::new),
            Err(e) => eprintln!("x100: the merge request of {task} was not summarized: {e}"),
        }
    }
}

fn with_runs(reply: String, runs: &[x100_core::thread_search::BoundRun]) -> String {
    let Ok(serde_json::Value::Object(mut obj)) = serde_json::from_str(&reply) else {
        return reply;
    };
    obj.insert("runs".into(), serde_json::json!(runs));
    serde_json::Value::Object(obj).to_string()
}
