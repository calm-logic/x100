//! Reading threads: what one driver, and each subagent it spawned, saw and did.
//!
//! A thread's rows come from two places that share no order: the agent's transcript, whose
//! positions count per agent and whose entries say which driver and which spawning call they
//! belong to, and the project's log, where the gate's rulings on the driver's actions are. One
//! cursor holds a place in each, and [`x100_core::thread::merge`] puts what each holds after it
//! into one page, so a page may end between two events of the project, and a ruling that comes
//! after the thread's last transcript entry is a row like any other.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;
use x100_core::driver::{DriverState, View};
use x100_core::fold::DriverRecord;
use x100_core::id::{AgentId, DriverId, TaskId};
use x100_core::thread::{Capture, Cursor, Slice, ThreadInfo, ThreadKey, ThreadState, merge};
use x100_core::transcript::{Entry, Item, Partial, SubEnd, SubEvent};
use x100_proto::{ErrorCode, RpcError};
use x100_store::{ProjectStore, ThreadSummary};

use crate::methods::store_error;

/// The most rows one page holds, of both sources together.
pub const MOST_ROWS: u32 = 500;

fn not_found(key: &ThreadKey) -> RpcError {
    RpcError::new(ErrorCode::NotFound, format!("no thread {key}"))
}

/// Every thread of the agents asked for, oldest first. `task` keeps those that acted for it.
pub fn list(
    store: &ProjectStore,
    agent: Option<AgentId>,
    task: Option<TaskId>,
) -> Result<Vec<ThreadInfo>, RpcError> {
    let agents: Vec<AgentId> = match agent {
        Some(a) => {
            if store.log.with_state(|s| s.agent(a).is_none()) {
                return Err(RpcError::new(ErrorCode::NotFound, format!("no agent {a}")));
            }
            vec![a]
        }
        None => store.log.with_state(|s| s.agents().map(|a| a.id).collect()),
    };
    let mut out = Vec::new();
    for agent in agents {
        out.extend(infos(store, agent).map_err(|e| store_error(&e))?);
    }
    if let Some(task) = task {
        out.retain(|t| t.task == Some(task));
    }
    out.sort_by_key(|t| (t.started, t.key.clone()));
    Ok(out)
}

/// One thread's header.
pub fn info(store: &ProjectStore, key: &ThreadKey) -> Result<ThreadInfo, RpcError> {
    if store.log.with_state(|s| s.agent(key.agent).is_none()) {
        return Err(RpcError::new(
            ErrorCode::NotFound,
            format!("no agent {}", key.agent),
        ));
    }
    infos(store, key.agent)
        .map_err(|e| store_error(&e))?
        .into_iter()
        .find(|t| t.key == *key)
        .ok_or_else(|| not_found(key))
}

/// The rows of a thread after a cursor, at most `limit` of them.
pub fn read(
    store: &ProjectStore,
    key: &ThreadKey,
    after: Cursor,
    limit: u32,
) -> Result<Slice, RpcError> {
    let limit = limit.clamp(1, MOST_ROWS) as usize;
    let transcript = store
        .transcripts
        .read_thread(
            key.agent,
            key.driver,
            key.call.as_deref(),
            after.transcript,
            limit,
        )
        .map_err(|e| store_error(&e))?;
    // The gate's steps are the driver's own thread's: a subagent's calls are the driver's to
    // answer for, and the driver's actions are what the project's log holds.
    let actions = if key.is_child() {
        Vec::new()
    } else {
        store.log.with_state(|s| {
            let task = s.driver(key.driver).and_then(|d| d.task);
            s.action_rows(key.driver, task, after.events, limit)
        })
    };
    Ok(merge(after, transcript, actions, limit))
}

/// Each thread of one agent, built from what the transcript holds and the driver's record.
fn infos(store: &ProjectStore, agent: AgentId) -> x100_store::Result<Vec<ThreadInfo>> {
    let summaries = store.transcripts.threads(agent)?;
    let mut lifecycles: BTreeMap<DriverId, Vec<(String, Entry)>> = BTreeMap::new();
    for driver in summaries
        .iter()
        .filter(|t| t.call.is_none())
        .map(|t| t.driver)
    {
        let events = store
            .transcripts
            .read_kind(agent, driver, "subagent")?
            .into_iter()
            .filter_map(|(_, e)| match &e.item {
                Item::Subagent { call, .. } => Some((call.clone(), e)),
                _ => None,
            })
            .collect();
        lifecycles.insert(driver, events);
    }
    // A subagent known only from its start, partial capture or end has no entries of its own, and
    // is a thread all the same: its spawning call and what is said of its capture are known.
    let mut summaries = summaries;
    for (driver, events) in &lifecycles {
        let mut calls: Vec<&String> = events.iter().map(|(c, _)| c).collect();
        calls.dedup();
        for call in calls {
            if summaries
                .iter()
                .any(|t| t.driver == *driver && t.call.as_ref() == Some(call))
            {
                continue;
            }
            let of: Vec<_> = events.iter().filter(|(c, _)| c == call).collect();
            let (first, last) = (of[0].1.clone(), of[of.len() - 1].1.clone());
            summaries.push(ThreadSummary {
                driver: *driver,
                call: Some(call.clone()),
                entries: 0,
                first: x100_core::transcript::Pos(0),
                last: x100_core::transcript::Pos(0),
                started: first.at,
                latest: last.at,
                task: first.task,
                historical: false,
            });
        }
    }
    let mut out = Vec::new();
    for summary in &summaries {
        let key = ThreadKey {
            agent,
            driver: summary.driver,
            call: summary.call.clone(),
        };
        let record = store.log.with_state(|s| s.driver(summary.driver).cloned());
        let own = lifecycles
            .get(&summary.driver)
            .map(Vec::as_slice)
            .unwrap_or_default();
        out.push(match &summary.call {
            None => driver_thread(key, summary, record.as_ref(), own),
            Some(call) => child_thread(key, summary, record.as_ref(), call, own),
        });
    }
    Ok(out)
}

fn driver_thread(
    key: ThreadKey,
    summary: &ThreadSummary,
    record: Option<&DriverRecord>,
    children: &[(String, Entry)],
) -> ThreadInfo {
    let why: Vec<Partial> = children
        .iter()
        .filter_map(|(_, e)| match &e.item {
            Item::Subagent {
                event: SubEvent::Partial { why },
                ..
            } => Some(why.clone()),
            _ => None,
        })
        .fold(Vec::new(), |mut all, p| {
            if !all.contains(&p) {
                all.push(p);
            }
            all
        });
    let (state, how) = match record.map(|r| &r.state) {
        None => (ThreadState::Unknown, None),
        Some(DriverState::Warm) => (ThreadState::Idle, None),
        Some(DriverState::Ended(reason)) => (ThreadState::Ended, Some(say(reason))),
        Some(DriverState::Failed(failure)) => (ThreadState::Failed, Some(say(failure))),
        Some(_) => (ThreadState::Running, None),
    };
    ThreadInfo {
        key,
        task: summary.task.or(record.and_then(|r| r.driver.task)),
        harness: record.map(|r| r.driver.harness),
        model: record.map(|r| r.driver.model.0.clone()),
        effort: record.map(|r| r.driver.effort),
        started: Some(record.map_or(summary.started, |r| r.started)),
        ended: record.and_then(|r| r.ended),
        state,
        how,
        entries: summary.entries,
        capture: if why.is_empty() {
            Capture::Whole
        } else {
            Capture::Partial { why }
        },
        kind: None,
        description: None,
        historical: summary.historical,
        terminal: record.is_some_and(|r| r.driver.view == View::Terminal),
    }
}

fn child_thread(
    key: ThreadKey,
    summary: &ThreadSummary,
    record: Option<&DriverRecord>,
    call: &str,
    lifecycle: &[(String, Entry)],
) -> ThreadInfo {
    let mut info = ThreadInfo {
        key,
        task: summary.task.or(record.and_then(|r| r.driver.task)),
        harness: record.map(|r| r.driver.harness),
        model: record.map(|r| r.driver.model.0.clone()),
        effort: None,
        started: Some(summary.started),
        ended: None,
        state: ThreadState::Running,
        how: None,
        entries: summary.entries,
        capture: Capture::Whole,
        kind: None,
        description: None,
        historical: false,
        terminal: record.is_some_and(|r| r.driver.view == View::Terminal),
    };
    let mut why = Vec::new();
    for (_, entry) in lifecycle.iter().filter(|(c, _)| c == call) {
        let Item::Subagent { event, .. } = &entry.item else {
            continue;
        };
        match event {
            SubEvent::Started {
                kind,
                description,
                model,
                ..
            } => {
                info.started = Some(entry.at);
                info.kind = kind.clone();
                info.description = description.clone();
                if model.is_some() {
                    info.model = model.clone();
                }
            }
            SubEvent::Ended { how } => {
                info.ended = Some(entry.at);
                match how {
                    SubEnd::Completed { .. } => {
                        info.state = ThreadState::Ended;
                        info.how = Some("completed".into());
                    }
                    SubEnd::Failed { detail } => {
                        info.state = ThreadState::Failed;
                        info.how = Some(format!("failed: {detail}"));
                    }
                }
            }
            SubEvent::Partial { why: w } if !why.contains(w) => why.push(w.clone()),
            SubEvent::Partial { .. } => {}
        }
    }
    if !why.is_empty() {
        info.capture = Capture::Partial { why };
    }
    info
}

/// A reason in words: its serde form, flattened. `{"retired":"warm_too_long"}` reads as
/// `retired: warm too long`.
fn say<T: Serialize>(reason: &T) -> String {
    fn words(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::String(s) => out.push(s.replace('_', " ")),
            Value::Object(m) => {
                for (k, v) in m {
                    out.push(k.replace('_', " "));
                    words(v, out);
                }
            }
            Value::Null => {}
            other => out.push(other.to_string()),
        }
    }
    let mut parts = Vec::new();
    words(
        &serde_json::to_value(reason).unwrap_or(Value::Null),
        &mut parts,
    );
    parts.join(": ")
}
