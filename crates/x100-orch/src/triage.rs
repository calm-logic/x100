//! Fast daemon-side triage backed by the connected decision model (Jev, Gemini Decision 1, or
//! OpenAI Decisions):
//!
//! 1. Per-turn effort routing (`route_turn`) for follow-up turns when no warm driver is open and
//!    no explicit builder override or pinned model applies.
//! 2. Worker comment wake suppression (`should_suppress_comment_wake`) so pure FYI comments are
//!    recorded in the thread without waking an expensive harness turn.
//! 3. Merge-check failure flake triage (`should_retry_check_failure`) so high-confidence transient
//!    infra flakes are retried once automatically inside `check.rs`.
//! 4. Parallel batch classification (`finish_classify_batch`) backing the `classify_batch` tool.
//!
//! Every daemon hook is a zero-cost no-op when no decision model is connected, and fails open on
//! timeouts or errors so agent work is never blocked.

use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use tokio::sync::Semaphore;
use x100_core::action::{Action, Decision};
use x100_core::comment::Target as CommentTarget;
use x100_core::effort::Effort;
use x100_core::fold::ProjectState;
use x100_core::harness::OneOffPurpose;
use x100_core::id::{AgentId, InboxItemId, TaskId};
use x100_core::inbox::InboxItem;
use x100_gate::triage;

use crate::Shared;
use crate::ctx::{Events, ProjectCtx};
use crate::gate;
use crate::oneoff::{Called, CalledDynamic, OneOff, OneOffDynamic, call, call_dynamic};
use crate::settle::deliver;
use crate::store::blocking;
use crate::tools::ClassifyBatchJob;

/// Fast upper bound for background daemon triage calls. If the decision model is slower than this,
/// we fall back to normal routing/waking rather than adding latency.
const TRIAGE_WITHIN: Duration = Duration::from_secs(3);

/// Upper bound for each item call inside an explicit `classify_batch` tool invocation.
const BATCH_ITEM_WITHIN: Duration = Duration::from_secs(15);

/// Maximum concurrent decision-model requests per `classify_batch` call.
const BATCH_CONCURRENCY: usize = 8;

/// A pending `classify_batch` tool call executed outside the project's writer lock.
pub(crate) struct PendingClassifyBatch {
    pub action: Action,
    pub job: ClassifyBatchJob,
    pub tell: bool,
}

/// Asks the connected decision model for an advisory effort level for `agent`'s next cold turn.
/// Returns `None` when no decision model is connected, when the agent's range has only one effort,
/// when the builder supplied an explicit turn override, or on any timeout/error.
pub(crate) async fn route_turn(
    shared: &Arc<Shared>,
    ctx: &Arc<ProjectCtx>,
    agent: AgentId,
    slot_task: Option<TaskId>,
    items: &[InboxItemId],
) -> Option<Effort> {
    if (shared.settings)().active_decision_model().is_none() || items.is_empty() {
        return None;
    }
    let read_ctx = Arc::clone(ctx);
    let ids = items.to_vec();
    let candidate = blocking(move || {
        read_ctx.store.log.with_state(|s| {
            let project = s.project()?;
            let record = s.agent(agent)?;
            // A task with its own list of models says the effort of each: nothing to choose.
            let current = s.current_task(agent).map(|t| t.task.id);
            let task = x100_core::driver::acts_for(record.max_concurrency, slot_task, current);
            if task
                .and_then(|t| s.task(t))
                .and_then(|t| t.state.assignment())
                .is_some_and(|a| a.assignee == agent && !a.models.is_empty())
            {
                return None;
            }
            let range = project.team.effort(agent)?;
            // Nothing to choose when the range allows only one effort (including right after R5
            // rated the chief's first message).
            if range.min() == range.max() {
                return None;
            }
            // Do not override the builder's own pick for the chief, kept from an earlier
            // message. An agent fixed only to the pick's model still has its effort to choose.
            let pick = x100_router::pick_for(s, agent, x100_core::driver::Purpose::Work);
            if pick.any() && !pick.fixed {
                return None;
            }
            let summary = summarize_items(s, agent, &ids);
            if summary.is_empty() {
                return None;
            }
            Some((record.role.clone(), range, summary))
        })
    })
    .await;
    let (role, range, summary) = candidate?;
    let one = OneOff {
        agent,
        driver: None,
        purpose: OneOffPurpose::RouteTurn { agent },
        asking: triage::turn_asking(&role, &summary),
        within: TRIAGE_WITHIN,
        again_after: &[],
    };
    let (called, events) = call(shared, ctx, one).await;
    record_events(ctx, events).await;
    match called {
        Called::Answered { picks, .. } => {
            let route = triage::turn_decision(&picks);
            Some(range.clamp(route.effort))
        }
        Called::NotConnected | Called::NoAnswer { .. } => None,
    }
}

/// Decides whether a worker's comment (with no explicit `@mentions`) is purely FYI/acknowledgment
/// and should skip waking its recipients. Returns `false` (wake normally) whenever no decision
/// model is connected, when unsure, or on any error.
pub(crate) async fn should_suppress_comment_wake(
    shared: &Arc<Shared>,
    ctx: &Arc<ProjectCtx>,
    author: AgentId,
    on: &CommentTarget,
    body: &str,
) -> bool {
    if (shared.settings)().active_decision_model().is_none() {
        return false;
    }
    let read_ctx = Arc::clone(ctx);
    let target = on.clone();
    let info = blocking(move || {
        read_ctx.store.log.with_state(|s| {
            let role = s.agent(author)?.role.clone();
            let desc = match &target {
                CommentTarget::Task(t) => s
                    .task(*t)
                    .map(|r| format!("Task: {}", r.task.title))
                    .unwrap_or_else(|| format!("Task {t}")),
                CommentTarget::Spec(id) => s
                    .spec_entity(*id)
                    .map(|r| format!("Spec: {}", r.spec.title))
                    .unwrap_or_else(|| format!("Spec {id}")),
                CommentTarget::SpecItem { spec, item } => format!("{spec:?} item {item}"),
                CommentTarget::File(f) => format!("File {f}"),
            };
            Some((role, desc))
        })
    })
    .await;
    let Some((role, desc)) = info else {
        return false;
    };
    let one = OneOff {
        agent: author,
        driver: None,
        purpose: OneOffPurpose::TriageComment { agent: author },
        asking: triage::comment_asking(&desc, &role, body),
        within: TRIAGE_WITHIN,
        again_after: &[],
    };
    let (called, events) = call(shared, ctx, one).await;
    record_events(ctx, events).await;
    match called {
        Called::Answered { picks, .. } => triage::comment_decision(&picks).suppress_wake(),
        Called::NotConnected | Called::NoAnswer { .. } => false,
    }
}

/// Asks the connected decision model whether a failing merge check looks like a high-confidence
/// transient flake worth retrying once automatically.
pub(crate) async fn should_retry_check_failure(
    shared: &Arc<Shared>,
    ctx: &Arc<ProjectCtx>,
    task: TaskId,
    command: &str,
    exit: Option<i32>,
    output: &str,
) -> bool {
    if (shared.settings)().active_decision_model().is_none() {
        return false;
    }
    let read_ctx = Arc::clone(ctx);
    let payer_agent = blocking(move || {
        read_ctx.store.log.with_state(|s| {
            s.task(task)
                .and_then(|t| t.state.assignment())
                .map(|a| a.assignee)
                .or_else(|| s.project().map(|p| p.ceo))
        })
    })
    .await;
    let Some(agent) = payer_agent else {
        return false;
    };
    let one = OneOff {
        agent,
        driver: None,
        purpose: OneOffPurpose::TriageFailure { task },
        asking: triage::failure_asking(command, exit, output),
        within: TRIAGE_WITHIN,
        again_after: &[],
    };
    let (called, events) = call(shared, ctx, one).await;
    record_events(ctx, events).await;
    match called {
        Called::Answered { picks, .. } => triage::failure_decision(&picks).should_retry(),
        Called::NotConnected | Called::NoAnswer { .. } => false,
    }
}

/// Runs a `classify_batch` tool call in parallel outside the project's writer lock, records every
/// one-off call and charge, finishes the action, and returns the ordered JSON results.
pub(crate) async fn finish_classify_batch(
    ctx: Arc<ProjectCtx>,
    shared: Option<Arc<Shared>>,
    pending: Box<PendingClassifyBatch>,
) -> Result<String, String> {
    let PendingClassifyBatch { action, job, tell } = *pending;
    let id = action.id;
    let agent = action.agent;
    let driver = match &action.request {
        x100_core::action::Request::Tool { driver, .. } => Some(*driver),
        _ => None,
    };

    let outcome: Result<(Vec<serde_json::Value>, Events), String> = async {
        let shared =
            shared.ok_or_else(|| "this daemon cannot reach a decision model".to_owned())?;
        let sem = Arc::new(Semaphore::new(BATCH_CONCURRENCY));
        let mut set = tokio::task::JoinSet::new();
        for (idx, item) in job.items.iter().enumerate() {
            let sem = Arc::clone(&sem);
            let shared = Arc::clone(&shared);
            let ctx = Arc::clone(&ctx);
            let asking = triage::batch_asking(&job.question, &job.options, item);
            set.spawn(async move {
                let _permit = sem.acquire_owned().await.expect("semaphore open");
                let one = OneOffDynamic {
                    agent,
                    driver,
                    purpose: OneOffPurpose::ClassifyBatch { agent },
                    asking,
                    within: BATCH_ITEM_WITHIN,
                    again_after: &[Duration::from_millis(400)],
                };
                let (called, events) = call_dynamic(&shared, &ctx, one).await;
                (idx, called, events)
            });
        }
        let mut ordered: Vec<Option<serde_json::Value>> = vec![None; job.items.len()];
        let mut all_events = Events::new();
        while let Some(joined) = set.join_next().await {
            let (idx, called, events) =
                joined.map_err(|e| format!("batch classification task failed: {e}"))?;
            all_events.extend(events);
            match called {
                CalledDynamic::Answered { picks, .. } => {
                    let pick = picks
                        .into_iter()
                        .next()
                        .ok_or_else(|| "decision model returned no classification".to_owned())?;
                    ordered[idx] = Some(json!({
                        "index": idx,
                        "choice": pick.option,
                        "confidence": pick.confidence,
                    }));
                }
                CalledDynamic::NotConnected => {
                    return Err(
                        "no decision model is connected: connect Jev, Gemini Decision 1, or \
                         OpenAI Decisions in Settings first"
                            .into(),
                    );
                }
                CalledDynamic::NoAnswer { why, .. } => {
                    ordered[idx] = Some(json!({
                        "index": idx,
                        "error": why,
                    }));
                }
            }
        }
        let results: Vec<serde_json::Value> = ordered.into_iter().flatten().collect();
        Ok((results, all_events))
    }
    .await;

    match outcome {
        Ok((results, mut events)) => {
            let reply = json!({ "results": results }).to_string();
            let reply_for_tell = reply.clone();
            let appended = blocking(move || {
                let w = ctx.writer();
                events.push(gate::finished(id, None));
                if tell {
                    events.push(deliver(
                        w.clock(),
                        agent,
                        x100_gate::tell_agent(id, Decision::Approved, Some(reply_for_tell)),
                    ));
                }
                w.append(events)
                    .map(drop)
                    .map_err(|e| format!("the log refused it: {e}"))
            })
            .await;
            appended?;
            Ok(reply)
        }
        Err(why) => {
            let err_copy = why.clone();
            let _ = blocking(move || {
                let w = ctx.writer();
                let mut events = vec![gate::finished(id, Some(err_copy.clone()))];
                if tell {
                    events.push(deliver(
                        w.clock(),
                        agent,
                        x100_gate::tell_agent(
                            id,
                            Decision::Approved,
                            Some(format!("It could not be carried out: {err_copy}")),
                        ),
                    ));
                }
                w.append(events)
            })
            .await;
            Err(why)
        }
    }
}

async fn record_events(ctx: &Arc<ProjectCtx>, events: Events) {
    if events.is_empty() {
        return;
    }
    let ctx = Arc::clone(ctx);
    if let Err(e) = blocking(move || ctx.writer().append(events)).await {
        eprintln!("x100: could not record triage call events: {e}");
    }
}

fn summarize_items(state: &ProjectState, agent: AgentId, ids: &[InboxItemId]) -> String {
    let Some(record) = state.agent(agent) else {
        return String::new();
    };
    let mut lines = Vec::new();
    for id in ids {
        let Some(item) = record.items.get(id) else {
            continue;
        };
        match item {
            InboxItem::Message { message } => {
                if let Some(m) = state.message(*message) {
                    lines.push(format!("Message: {}", m.message.body));
                }
            }
            InboxItem::Task { task } => {
                if let Some(t) = state.task(*task) {
                    lines.push(format!("Task: {} - {}", t.task.title, t.task.ask));
                }
            }
            InboxItem::Report { task } => {
                if let Some(t) = state.task(*task) {
                    lines.push(format!("Report on task: {}", t.task.title));
                }
            }
            InboxItem::Comment { on, comment } => {
                if let Some(body) = state.thread(on.clone()).and_then(|t| {
                    t.iter()
                        .filter_map(|e| e.comment())
                        .find(|c| c.id == *comment)
                        .map(|c| c.body.as_str())
                }) {
                    lines.push(format!("Comment: {body}"));
                }
            }
            InboxItem::Decision {
                decision, result, ..
            } => {
                lines.push(format!(
                    "Decision {:?}: {}",
                    decision,
                    result.as_deref().unwrap_or("")
                ));
            }
            InboxItem::Finished { result, .. } => {
                lines.push(format!("Background action finished: {result}"));
            }
            InboxItem::NotMerged { task, why } => {
                let title = state
                    .task(*task)
                    .map(|t| t.task.title.as_str())
                    .unwrap_or("task");
                lines.push(format!("Not merged ({title}): {why}"));
            }
            InboxItem::Job { note, .. } => lines.push(format!("Scheduled wake: {note}")),
            _ => {}
        }
    }
    lines.join("\n")
}
