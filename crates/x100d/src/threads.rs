use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;
use x100_core::driver::{DriverState, View};
use x100_core::fold::DriverRecord;
use x100_core::id::{AgentId, DriverId, RunId, TaskId};
use x100_core::thread::{
    Capture, ItemBody, Partial, Pos, Slice, SubEnd, ThreadAddress, ThreadInfo, ThreadItem,
    ThreadKey, ThreadState,
};
use x100_proto::{ErrorCode, RpcError};
use x100_store::{ProjectStore, ThreadSummary};

use crate::methods::store_error;

pub const MOST_ROWS: u32 = 500;

fn not_found(key: &ThreadKey) -> RpcError {
    RpcError::new(ErrorCode::NotFound, format!("no thread {key}"))
}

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

pub fn info(store: &ProjectStore, key: &ThreadKey) -> Result<ThreadInfo, RpcError> {
    if store.log.with_state(|s| s.agent(key.agent).is_none()) {
        return Err(RpcError::new(
            ErrorCode::NotFound,
            format!("no agent {}", key.agent),
        ));
    }
    let listed = infos(store, key.agent)
        .map_err(|e| store_error(&e))?
        .into_iter()
        .find(|t| t.key == *key);
    if let Some(found) = listed {
        return Ok(found);
    }
    let record = store.log.with_state(|s| {
        s.driver(key.driver)
            .filter(|d| d.driver.agent == key.agent && key.call.is_none())
            .cloned()
    });
    let Some(record) = record else {
        return Err(not_found(key));
    };
    let empty = ThreadSummary {
        thread: key.to_string(),
        driver: key.driver,
        run: Some(record.driver.run),
        call: None,
        entries: 0,
        first: Pos(0),
        last: Pos(0),
        started: record.started,
        latest: record.started,
        task: None,
        historical: false,
    };
    Ok(driver_thread(key.clone(), &empty, Some(&record), &[]))
}

pub fn address_info(
    store: &ProjectStore,
    address: &ThreadAddress,
) -> Result<Option<ThreadInfo>, RpcError> {
    match address {
        ThreadAddress::Run(key) => Ok(Some(info(store, key)?)),
        ThreadAddress::Named(name) => {
            if let Ok(task) = name.parse::<TaskId>()
                && store.log.with_state(|s| s.task(task).is_none())
            {
                return Err(RpcError::new(
                    ErrorCode::NotFound,
                    format!("no task {task}"),
                ));
            }
            Ok(None)
        }
    }
}

pub fn read(
    store: &ProjectStore,
    address: &ThreadAddress,
    after: Option<Pos>,
    limit: u32,
) -> Result<Slice, RpcError> {
    let limit = limit.clamp(1, MOST_ROWS) as usize;
    let thread = address.thread_name();
    let mut rows = store
        .threads
        .read_thread(&thread, after, limit + 1)
        .map_err(|e| store_error(&e))?;
    let more = rows.len() > limit;
    rows.truncate(limit);
    let cursor = rows.last().map(|r| r.position).or(after);
    Ok(Slice { rows, cursor, more })
}

fn infos(store: &ProjectStore, agent: AgentId) -> x100_store::Result<Vec<ThreadInfo>> {
    let mut summaries = store.threads.list_threads(agent)?;
    let mut lifecycles: BTreeMap<DriverId, Vec<ThreadItem>> = BTreeMap::new();
    for summary in summaries.iter().filter(|t| t.call.is_none()) {
        let mut events = store
            .threads
            .read_thread_kind(&summary.thread, "subagent_start")?;
        events.extend(
            store
                .threads
                .read_thread_kind(&summary.thread, "subagent_end")?,
        );
        events.extend(
            store
                .threads
                .read_thread_kind(&summary.thread, "capture_gap")?,
        );
        events.sort_by_key(|i| i.position);
        lifecycles.insert(summary.driver, events);
    }
    for (driver, events) in &lifecycles {
        let mut calls: Vec<String> = events
            .iter()
            .filter_map(|e| subagent_call(&e.body).map(str::to_owned))
            .collect();
        calls.sort();
        calls.dedup();
        for call in calls {
            if summaries
                .iter()
                .any(|t| t.driver == *driver && t.call.as_deref() == Some(call.as_str()))
            {
                continue;
            }
            let of: Vec<&ThreadItem> = events
                .iter()
                .filter(|e| subagent_call(&e.body) == Some(call.as_str()))
                .collect();
            let (first, last) = (of[0], of[of.len() - 1]);
            let child_run = of.iter().find_map(|e| match &e.body {
                ItemBody::SubagentStart { child_run, .. } => *child_run,
                _ => None,
            });
            summaries.push(ThreadSummary {
                thread: ThreadKey::driver(agent, *driver).child(&call).to_string(),
                driver: *driver,
                run: child_run,
                call: Some(call),
                entries: 0,
                first: Pos(0),
                last: Pos(0),
                started: first.at,
                latest: last.at,
                task: first.task_id,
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

fn subagent_call(body: &ItemBody) -> Option<&str> {
    match body {
        ItemBody::SubagentStart { call, .. } | ItemBody::SubagentEnd { call, .. } => {
            Some(call.as_str())
        }
        ItemBody::CaptureGap { call, .. } => call.as_deref(),
        _ => None,
    }
}

fn driver_thread(
    key: ThreadKey,
    summary: &ThreadSummary,
    record: Option<&DriverRecord>,
    lifecycle: &[ThreadItem],
) -> ThreadInfo {
    let why: Vec<Partial> = lifecycle
        .iter()
        .filter_map(|e| match &e.body {
            ItemBody::CaptureGap { why, .. } => Some(why.clone()),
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
        run: summary.run.or_else(|| record.map(|r| r.driver.run)),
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
    lifecycle: &[ThreadItem],
) -> ThreadInfo {
    let mut info = ThreadInfo {
        key,
        run: summary
            .run
            .or_else(|| record.map(|r| RunId::subagent(r.driver.run, call))),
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
    for entry in lifecycle
        .iter()
        .filter(|e| subagent_call(&e.body) == Some(call))
    {
        match &entry.body {
            ItemBody::SubagentStart {
                child_run,
                kind,
                description,
                model,
                ..
            } => {
                info.started = Some(entry.at);
                if child_run.is_some() {
                    info.run = *child_run;
                }
                info.kind = kind.clone();
                info.description = description.clone();
                if model.is_some() {
                    info.model = model.clone();
                }
            }
            ItemBody::SubagentEnd { how, .. } => {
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
            ItemBody::CaptureGap { why: w, .. } if !why.contains(w) => why.push(w.clone()),
            _ => {}
        }
    }
    if !why.is_empty() {
        info.capture = Capture::Partial { why };
    }
    info
}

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
