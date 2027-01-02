use std::collections::HashMap;
use std::time::Duration;

use serde_json::{Value, json};
use x100_core::capacity::UsageWindow;
use x100_core::harness::{Blocked, ProviderFailure};
use x100_core::id::InboxItemId;
use x100_core::ledger::CostBasis;
use x100_core::money::{Money, Price, Usage};
use x100_core::run::{ContextFill, Failure};

use super::{VERSIONS, effort_name};
use crate::failure::{classify_codex, is_prompt_too_long, login_not_saved};
use crate::handle::InputError;
use crate::harness::{ConnectionSpec, Permissions};
use crate::limits::{self, window_of_minutes};
use crate::output::{ConnectionOutput, Decision, PermissionId, PermissionRequest, Spent, TurnEnd};
use crate::protocol::{Effects, Input, Protocol, Ready};
use crate::source::Sources;
use crate::terminal::{Reported, Status};

const CODE_MODE_UNAVAILABLE: &str = "Code Mode is unavailable because";
const FAILS_CLOSED: &str = "Code mode will fail closed";

#[derive(Debug)]
enum Request {
    Initialize,
    ThreadStart,
    ThreadResume,
    Materialize,
    Name,
    TurnStart(u32),
    Steer { turn: u32, items: Vec<InboxItemId> },
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Turn,
    Compaction,
}

pub(crate) struct CodexRpc {
    system_prompt: String,
    pending_initial: Option<String>,
    model: String,
    effort: &'static str,
    cwd: String,
    approval: &'static str,
    expects_tools: bool,
    attached: bool,
    persist: bool,
    resume: Option<String>,
    name: String,
    price: Price,
    next_id: u64,
    requests: HashMap<u64, Request>,
    version: String,
    warnings: Vec<String>,
    thread: Option<String>,
    turn: Option<String>,
    turn_seq: u32,
    early_users: Vec<(String, Value)>,
    sources: Sources,
    phase: Option<Phase>,
    interrupt_waiting: bool,
    spent: Spent,
    request_open: bool,
    last: Option<(u64, u64)>,
    changes: HashMap<String, Value>,
    commands: HashMap<String, (String, Option<String>)>,
    deltas: HashMap<String, Delta>,
    waking: bool,
    approvals: HashMap<String, Value>,
    windows: Vec<UsageWindow>,
}

const SHOW_EVERY: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Streamed {
    Text,
    Reasoning,
    Output,
}

#[derive(Debug)]
struct Delta {
    kind: Streamed,
    text: String,
    unshown: bool,
}

const ATTACHED_NOTE: &str = "This session is driven by x100. The builder watches it in a terminal.";

fn nothing_spent() -> Spent {
    Spent {
        usage: Usage::default(),
        cost: Money::ZERO,
        basis: CostBasis::Listed,
    }
}

fn command_text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" "),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn collect_reasoning_text(item: &Value) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for field in ["summary", "content"] {
        if let Some(arr) = item[field].as_array() {
            for entry in arr {
                let text = entry
                    .as_str()
                    .or_else(|| entry["text"].as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                if let Some(t) = text
                    && !parts.contains(&t)
                {
                    parts.push(t);
                }
            }
        }
    }
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

fn user_message_text(item: &Value) -> Option<String> {
    if let Some(text) = item["text"].as_str().filter(|s| !s.is_empty()) {
        return Some(text.to_owned());
    }
    let parts: Vec<&str> = item["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p["text"].as_str().or_else(|| p.as_str()))
        .filter(|s| !s.is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.join("\n"))
}

impl CodexRpc {
    pub(crate) fn new(spec: &ConnectionSpec, price: Price, attached: bool) -> Self {
        Self {
            system_prompt: spec.system_prompt.clone(),
            pending_initial: (!spec.initial_context.is_empty())
                .then(|| spec.initial_context.clone()),
            model: spec.model.0.clone(),
            effort: effort_name(spec.effort),
            cwd: spec.dir.display().to_string(),
            approval: match spec.permissions {
                Permissions::AllowAll => "never",
                Permissions::AskDaemon => "untrusted",
            },
            expects_tools: spec.tools.is_some(),
            attached,
            persist: attached || spec.session_dir.is_some(),
            resume: spec.resume.clone(),
            name: format!("x100 connection {}", spec.lease),
            price,
            next_id: 0,
            requests: HashMap::new(),
            version: String::new(),
            warnings: Vec::new(),
            thread: None,
            turn: None,
            turn_seq: 0,
            early_users: Vec::new(),
            sources: Sources::new(spec.lease),
            phase: None,
            interrupt_waiting: false,
            spent: nothing_spent(),
            request_open: false,
            last: None,
            changes: HashMap::new(),
            commands: HashMap::new(),
            deltas: HashMap::new(),
            waking: false,
            approvals: HashMap::new(),
            windows: Vec::new(),
        }
    }

    fn scope(&self) -> String {
        format!("codex:{}", self.thread.as_deref().unwrap_or("default"))
    }

    fn item_source(&self, kind: &str, id: &str) -> Option<String> {
        (!id.is_empty()).then(|| format!("{}:{kind}:{id}", self.scope()))
    }

    fn next_source(&mut self, tag: &str) -> String {
        let scope = self.scope();
        self.sources.next(&scope, tag)
    }

    fn request(&mut self, kind: Request, method: &str, params: Value, fx: &mut Effects) {
        self.next_id += 1;
        self.requests.insert(self.next_id, kind);
        fx.send_json(
            &json!({ "jsonrpc": "2.0", "id": self.next_id, "method": method, "params": params }),
        );
    }

    fn on_response(&mut self, message: &Value, fx: &mut Effects) {
        let kind = message["id"]
            .as_u64()
            .and_then(|id| self.requests.remove(&id))
            .unwrap_or(Request::Other);
        let error = message.get("error");
        let result = &message["result"];
        match (kind, error) {
            (Request::Initialize, None) => {
                let agent = result["userAgent"].as_str().unwrap_or_default();
                let version = agent
                    .split_once('/')
                    .map(|(_, rest)| rest.split_whitespace().next().unwrap_or_default())
                    .unwrap_or_default();
                match VERSIONS.check(version) {
                    Ok(warning) => {
                        self.version = version.to_owned();
                        self.warnings.extend(warning);
                    }
                    Err(reason) => {
                        fx.started = Some(Err(reason));
                        return;
                    }
                }
                fx.send_json(&json!({ "jsonrpc": "2.0", "method": "initialized" }));
                if let Some(thread_id) = self.resume.clone() {
                    let params = json!({
                        "threadId": thread_id,
                        "model": self.model,
                        "cwd": self.cwd,
                        "approvalPolicy": self.approval,
                        "sandbox": "danger-full-access",
                        "excludeTurns": true,
                    });
                    self.request(Request::ThreadResume, "thread/resume", params, fx);
                } else {
                    let params = json!({
                        "model": self.model,
                        "cwd": self.cwd,
                        "approvalPolicy": self.approval,
                        "sandbox": "danger-full-access",
                        "developerInstructions": self.system_prompt,
                        "ephemeral": !self.persist,
                    });
                    self.request(Request::ThreadStart, "thread/start", params, fx);
                }
            }
            (Request::ThreadResume, None) => {
                self.thread = result["thread"]["id"]
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| self.resume.clone());
                self.ready(fx);
            }
            (Request::ThreadStart, None) => {
                self.thread = result["thread"]["id"].as_str().map(str::to_owned);
                if !self.attached {
                    self.ready(fx);
                    return;
                }
                let params = json!({
                    "threadId": self.thread,
                    "items": [{
                        "type": "message",
                        "role": "developer",
                        "content": [{ "type": "input_text", "text": ATTACHED_NOTE }],
                    }],
                });
                self.request(Request::Materialize, "thread/inject_items", params, fx);
            }
            (Request::Materialize, None) => {
                let params = json!({ "threadId": self.thread, "name": self.name });
                self.request(Request::Name, "thread/name/set", params, fx);
            }
            (Request::Name, None) => self.ready(fx),
            (Request::TurnStart(seq), _)
                if seq != self.turn_seq || self.phase != Some(Phase::Turn) => {}
            (Request::TurnStart(seq), None) => {
                self.turn = result["turn"]["id"]
                    .as_str()
                    .filter(|id| !id.is_empty())
                    .map(str::to_owned);
                for (turn, item) in std::mem::take(&mut self.early_users) {
                    if self.turn.as_ref() == Some(&turn) {
                        self.on_item(&item, true, fx);
                    }
                }
                if std::mem::take(&mut self.interrupt_waiting) {
                    self.interrupt(fx);
                } else if self.turn.is_some()
                    && self.thread.as_ref().is_some_and(|id| !id.is_empty())
                {
                    fx.emit(ConnectionOutput::SteerReady(seq));
                }
            }
            (Request::Steer { turn, items }, Some(error))
                if turn == self.turn_seq
                    && self.phase == Some(Phase::Turn)
                    && result.is_null()
                    && error["message"].is_string() =>
            {
                fx.emit(ConnectionOutput::SteerRefused { turn, items });
                let source = self.next_source("steer_error");
                fx.emit(
                    ConnectionOutput::Warning(
                        "Codex refused a steer. It can reach the turn on the next x100 tool result.".into(),
                    )
                    .placed(None, Some(source)),
                );
            }
            (Request::Steer { .. }, _) => {}
            (
                Request::Initialize
                | Request::ThreadStart
                | Request::ThreadResume
                | Request::Materialize
                | Request::Name,
                Some(error),
            ) => {
                fx.started = Some(Err(format!("Codex refused to start: {error}")));
            }
            (Request::TurnStart(_), Some(error)) => {
                let detail = format!("Codex refused the turn: {error}");
                fx.emit(ConnectionOutput::Failed(if is_prompt_too_long(&detail) {
                    Failure::PromptTooLong { detail }
                } else {
                    Failure::Error {
                        detail,
                        provider: None,
                    }
                }));
            }
            (Request::Other, Some(error)) => {
                let source = self.next_source("rpc_error");
                fx.emit(
                    ConnectionOutput::Warning(format!("Codex answered with an error: {error}"))
                        .placed(None, Some(source)),
                );
            }
            (Request::Other, None) => {}
        }
    }

    fn ready(&mut self, fx: &mut Effects) {
        fx.started = Some(Ok(Ready {
            version: self.version.clone(),
            warnings: std::mem::take(&mut self.warnings),
            session: self.thread.clone(),
        }));
    }

    fn on_server_request(&mut self, message: &Value, fx: &mut Effects) {
        let id = message["id"].clone();
        let params = &message["params"];
        let (tool, input) = match message["method"].as_str() {
            Some("item/commandExecution/requestApproval") => (
                "command",
                json!({ "command": params["command"], "cwd": params["cwd"] }),
            ),
            Some("item/fileChange/requestApproval") => {
                let item = params["itemId"].as_str().unwrap_or_default();
                let changes = self.changes.get(item).cloned().unwrap_or(Value::Null);
                ("file_change", json!({ "changes": changes }))
            }
            other => {
                fx.send_json(&json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": -32601, "message": format!("x100 does not handle {other:?}") },
                }));
                return;
            }
        };
        let ours = format!("rpc-{id}");
        self.approvals.insert(ours.clone(), id);
        fx.emit(ConnectionOutput::PermissionRequest(PermissionRequest {
            id: PermissionId(ours),
            tool: tool.to_owned(),
            input,
        }));
    }

    fn on_item(&mut self, item: &Value, completed: bool, fx: &mut Effects) {
        let id = item["id"].as_str().unwrap_or_default().to_owned();
        let status = item["status"].as_str().unwrap_or_default();
        self.open_request(item["type"].as_str(), fx);
        match (item["type"].as_str(), completed) {
            (Some("agentMessage"), true) => {
                let streamed = self.streamed(&id);
                let text = item["text"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .or(streamed)
                    .unwrap_or_default();
                if !text.is_empty() {
                    let source = self.item_source("item", &id);
                    fx.emit(ConnectionOutput::Text(text).placed(None, source));
                }
            }
            (Some("reasoning"), true) => {
                let streamed = self.streamed(&id);
                let text = collect_reasoning_text(item).or(streamed);
                if let Some(text) = text.filter(|t| !t.trim().is_empty()) {
                    let source = self.item_source("item", &id);
                    fx.emit(ConnectionOutput::Thinking(text).placed(None, source));
                }
            }
            (Some("userMessage"), true) => {
                if let Some(text) = user_message_text(item) {
                    let source = self.item_source("item", &id);
                    fx.emit(ConnectionOutput::InputConfirmed(text).placed(None, source));
                }
            }
            (Some("contextCompaction" | "ContextCompaction"), true) => {
                let source = self
                    .item_source("item", &id)
                    .unwrap_or_else(|| self.next_source("compact"));
                fx.emit(
                    ConnectionOutput::CompactionBoundary("context compacted".into())
                        .placed(None, Some(source)),
                );
            }
            (Some("collabAgentToolCall"), false) => {
                let source = self.item_source("call", &id);
                fx.emit(
                    ConnectionOutput::ToolCall {
                        id,
                        name: item["tool"].as_str().unwrap_or("collab").to_owned(),
                        input: json!({
                            "prompt": item["prompt"],
                            "model": item["model"],
                            "receivers": item["receiverThreadIds"],
                        }),
                    }
                    .placed(None, source),
                );
            }
            (Some("collabAgentToolCall"), true) => {
                let source = self.item_source("result", &id);
                fx.emit(
                    ConnectionOutput::ToolResult {
                        id,
                        output: json!({ "status": status, "agents": item["agentsStates"] })
                            .to_string(),
                        is_error: status == "failed",
                    }
                    .placed(None, source),
                );
            }
            (Some("commandExecution"), false) => {
                let command = command_text(&item["command"]);
                let cwd = item["cwd"].as_str().map(str::to_owned);
                self.commands
                    .insert(id.clone(), (command.clone(), cwd.clone()));
                let source = self.item_source("item", &id);
                fx.emit(
                    ConnectionOutput::Command {
                        id,
                        command,
                        cwd,
                        output: None,
                        exit_code: None,
                        is_error: false,
                    }
                    .placed_streaming(None, source, true),
                );
            }
            (Some("commandExecution"), true) => {
                let streamed = self.streamed(&id);
                let prev = self.commands.remove(&id);
                let command = match command_text(&item["command"]) {
                    c if !c.is_empty() => c,
                    _ => prev.as_ref().map(|(c, _)| c.clone()).unwrap_or_default(),
                };
                let cwd = item["cwd"]
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| prev.and_then(|(_, c)| c));
                let exit = item["exitCode"].as_i64();
                if status == "completed"
                    && exit == Some(0)
                    && let Some(actions) = item["commandActions"].as_array()
                    && actions
                        .iter()
                        .all(|a| a["type"] == "read" && a["path"].is_string())
                {
                    for (index, action) in actions.iter().enumerate() {
                        if let Some(path) = action["path"].as_str() {
                            self.show_file_read(
                                &x100_core::thread::display_read_call(&id, index),
                                "read_file",
                                path,
                                fx,
                            );
                        }
                    }
                }
                let output = item["aggregatedOutput"]
                    .as_str()
                    .map(str::to_owned)
                    .or(streamed)
                    .unwrap_or_else(|| format!("{status}, exit code {exit:?}"));
                let source = self.item_source("item", &id);
                fx.emit(
                    ConnectionOutput::Command {
                        id,
                        command,
                        cwd,
                        output: Some(output),
                        exit_code: exit,
                        is_error: status != "completed" || exit.is_some_and(|c| c != 0),
                    }
                    .placed(None, source),
                );
            }
            (Some("imageView"), true) if status.is_empty() || status == "completed" => {
                if let Some(path) = item["path"].as_str() {
                    self.show_file_read(&id, "view_image", path, fx);
                }
            }
            (Some("fileChange"), false) => {
                let changes = item["changes"].clone();
                self.changes.insert(id.clone(), changes.clone());
                let source = self.item_source("item", &id);
                fx.emit(
                    ConnectionOutput::FileChange {
                        id,
                        changes,
                        status: None,
                        is_error: false,
                    }
                    .placed_streaming(None, source, true),
                );
            }
            (Some("fileChange"), true) => {
                let changes = if !item["changes"].is_null() {
                    item["changes"].clone()
                } else {
                    self.changes.remove(&id).unwrap_or(Value::Null)
                };
                let source = self.item_source("item", &id);
                fx.emit(
                    ConnectionOutput::FileChange {
                        id,
                        changes,
                        status: Some(status.to_owned()),
                        is_error: status != "completed",
                    }
                    .placed(None, source),
                );
            }
            (Some("mcpToolCall"), false) => {
                let source = self.item_source("call", &id);
                fx.emit(
                    ConnectionOutput::ToolCall {
                        id,
                        name: format!(
                            "mcp__{}__{}",
                            item["server"].as_str().unwrap_or_default(),
                            item["tool"].as_str().unwrap_or_default()
                        ),
                        input: item["arguments"].clone(),
                    }
                    .placed(None, source),
                );
            }
            (Some("mcpToolCall"), true) => {
                let output = match item["result"]["content"].as_array() {
                    Some(parts) => parts
                        .iter()
                        .filter_map(|p| p["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n"),
                    None => item["error"].to_string(),
                };
                let source = self.item_source("result", &id);
                fx.emit(
                    ConnectionOutput::ToolResult {
                        id,
                        output,
                        is_error: status != "completed" || item["result"]["isError"] == true,
                    }
                    .placed(None, source),
                );
            }
            _ => {}
        }
    }

    fn open_request(&mut self, kind: Option<&str>, fx: &mut Effects) {
        let by_model = kind.is_some_and(|k| {
            !matches!(k, "userMessage" | "contextCompaction" | "ContextCompaction")
        });
        if !by_model || self.request_open {
            return;
        }
        self.request_open = true;
        let source = self.next_source("request");
        fx.emit(ConnectionOutput::ModelRequest.placed(None, Some(source)));
    }

    fn show_file_read(&self, id: &str, name: &str, path: &str, fx: &mut Effects) {
        if id.is_empty() || path.is_empty() {
            return;
        }
        fx.emit(
            ConnectionOutput::ToolCall {
                id: id.into(),
                name: name.into(),
                input: json!({ "path": path }),
            }
            .placed(None, self.item_source("call", id)),
        );
        fx.emit(
            ConnectionOutput::ToolResult {
                id: id.into(),
                output: String::new(),
                is_error: false,
            }
            .placed(None, self.item_source("result", id)),
        );
    }

    fn on_delta(&mut self, kind: Streamed, params: &Value, fx: &mut Effects) {
        let Some(id) = params["itemId"].as_str().filter(|s| !s.is_empty()) else {
            return;
        };
        let Some(delta) = params["delta"].as_str().filter(|s| !s.is_empty()) else {
            return;
        };
        self.open_request(Some("delta"), fx);
        let first = !self.deltas.contains_key(id);
        let held = self.deltas.entry(id.to_owned()).or_insert(Delta {
            kind,
            text: String::new(),
            unshown: false,
        });
        held.text.push_str(delta);
        held.unshown = true;
        if first {
            self.show(id.to_owned(), fx);
        } else if !self.waking {
            self.waking = true;
            fx.wake_after = Some(SHOW_EVERY);
        }
    }

    fn show(&mut self, id: String, fx: &mut Effects) {
        let source = self.item_source("item", &id);
        let Some(held) = self.deltas.get_mut(&id) else {
            return;
        };
        held.unshown = false;
        let text = held.text.clone();
        let output = match held.kind {
            Streamed::Text => ConnectionOutput::Text(text),
            Streamed::Reasoning => ConnectionOutput::Thinking(text),
            Streamed::Output => {
                let (command, cwd) = self.commands.get(&id).cloned().unwrap_or_default();
                ConnectionOutput::Command {
                    id,
                    command,
                    cwd,
                    output: Some(text),
                    exit_code: None,
                    is_error: false,
                }
            }
        };
        fx.emit(output.placed_streaming(None, source, true));
    }

    fn streamed(&mut self, id: &str) -> Option<String> {
        self.deltas.remove(id).map(|held| held.text)
    }

    fn on_token_usage(&mut self, usage: &Value) {
        self.request_open = false;
        let last = &usage["last"];
        let n = |k: &str| last[k].as_u64().unwrap_or(0);
        let (input, cached, written, output) = (
            n("inputTokens"),
            n("cachedInputTokens"),
            n("cacheWriteInputTokens"),
            n("outputTokens"),
        );
        let request = Usage {
            input: input.saturating_sub(cached).saturating_sub(written),
            output,
            cache_read: cached,
            cache_write_short: written,
            cache_write_long: 0,
        };
        self.spent.usage += request;
        self.spent.cost += self.price.cost(&request);
        if let Some(window) = usage["modelContextWindow"].as_u64() {
            self.last = Some((input + output, window));
        }
    }

    fn on_turn_completed(&mut self, turn: &Value, fx: &mut Effects) {
        self.request_open = false;
        self.deltas.clear();
        self.early_users.clear();
        let phase = self.phase.take();
        let turn_id = turn["id"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| self.turn.take())
            .unwrap_or_else(|| format!("t{}", self.turn_seq));
        self.turn = None;
        let spent = std::mem::replace(&mut self.spent, nothing_spent());
        let spent_source = Some(format!("{}:usage:{turn_id}", self.scope()));
        fx.emit(ConnectionOutput::Spent(spent).placed(None, spent_source));
        match turn["status"].as_str() {
            Some("failed") => {
                let error = &turn["error"];
                let detail = error["message"]
                    .as_str()
                    .unwrap_or("the turn failed")
                    .to_owned();
                if let Some(said) = login_not_saved("Codex", "codex login", &detail) {
                    fx.emit(ConnectionOutput::Failed(Failure::Error {
                        detail: said,
                        provider: Some(ProviderFailure::KeyRefused),
                    }));
                    return;
                }
                if error["codexErrorInfo"] == "contextWindowExceeded" || is_prompt_too_long(&detail)
                {
                    fx.emit(ConnectionOutput::Failed(Failure::PromptTooLong { detail }));
                    return;
                }
                let provider = match classify_codex(&error["codexErrorInfo"], &detail) {
                    Some(ProviderFailure::UsageLimit {
                        said,
                        resets_at: None,
                        backoff: None,
                    }) => Some(ProviderFailure::UsageLimit {
                        said,
                        resets_at: limits::spent_reset(&self.windows),
                        backoff: None,
                    }),
                    other => other,
                };
                fx.emit(ConnectionOutput::Failed(Failure::Error {
                    detail,
                    provider,
                }));
            }
            Some("interrupted") => fx.emit(ConnectionOutput::TurnEnded(TurnEnd::Interrupted)),
            _ if phase == Some(Phase::Compaction) => {
                self.last = None;
                fx.emit(ConnectionOutput::Compacted);
            }
            _ => {
                if let Some((used, window)) = self.last {
                    fx.emit(ConnectionOutput::Context(ContextFill { used, window }));
                }
                fx.emit(ConnectionOutput::TurnEnded(TurnEnd::Completed));
            }
        }
    }

    fn on_notification(&mut self, message: &Value, fx: &mut Effects) {
        let params = &message["params"];
        match message["method"].as_str() {
            Some("item/started") => self.on_item(&params["item"], false, fx),
            Some("item/completed") if params["item"]["type"] == "userMessage" => {
                if params["threadId"]
                    .as_str()
                    .is_some_and(|id| Some(id) != self.thread.as_deref())
                {
                    return;
                }
                if let Some(id) = params["turnId"].as_str() {
                    if self.turn.is_none() && self.phase == Some(Phase::Turn) {
                        self.early_users
                            .push((id.to_owned(), params["item"].clone()));
                        return;
                    }
                    if Some(id) != self.turn.as_deref() {
                        return;
                    }
                }
                self.on_item(&params["item"], true, fx);
            }
            Some("item/completed") => self.on_item(&params["item"], true, fx),
            Some("item/agentMessage/delta") => self.on_delta(Streamed::Text, params, fx),
            Some("item/reasoning/summaryTextDelta" | "item/reasoning/textDelta") => {
                self.on_delta(Streamed::Reasoning, params, fx)
            }
            Some("item/commandExecution/outputDelta") => {
                self.on_delta(Streamed::Output, params, fx)
            }
            Some("thread/compacted") => {
                self.request_open = false;
                let turn_id = params["turnId"].as_str().unwrap_or_default();
                let source = if turn_id.is_empty() {
                    self.next_source("compact")
                } else {
                    format!("{}:compact:{turn_id}", self.scope())
                };
                fx.emit(
                    ConnectionOutput::CompactionBoundary("thread compacted".into())
                        .placed(None, Some(source)),
                );
            }
            Some("thread/tokenUsage/updated") => self.on_token_usage(&params["tokenUsage"]),
            Some("turn/completed") => self.on_turn_completed(&params["turn"], fx),
            Some("mcpServer/startupStatus/updated")
                if self.expects_tools && params["status"] == "failed" =>
            {
                let source = self.next_source("mcp");
                fx.emit(
                    ConnectionOutput::Warning(format!(
                        "Codex could not reach the daemon's tools: {}",
                        params["error"]
                    ))
                    .placed(None, Some(source)),
                );
            }
            Some("account/rateLimits/updated") => self.on_limits(&params["rateLimits"], fx),
            Some("warning") => {
                let message = params["message"].as_str().unwrap_or_default();
                if message.contains(CODE_MODE_UNAVAILABLE) && message.contains(FAILS_CLOSED) {
                    fx.emit(ConnectionOutput::Failed(Failure::Unusable {
                        why: Blocked::ProgramMissing,
                        detail: format!(
                            "Codex is blocked until you act: its code mode failed closed, so its \
                             model cannot reach x100's tools. Codex said: {message}"
                        ),
                    }));
                } else if !message.is_empty() {
                    let source = self.next_source("warning");
                    fx.emit(
                        ConnectionOutput::Warning(format!("Codex: {message}"))
                            .placed(None, Some(source)),
                    );
                }
            }
            Some("configWarning") => {
                let source = self.next_source("config_warning");
                fx.emit(
                    ConnectionOutput::Warning(format!(
                        "Codex configuration: {}",
                        params["summary"]
                    ))
                    .placed(None, Some(source)),
                );
            }
            _ => {}
        }
    }

    fn on_limits(&mut self, limits: &Value, fx: &mut Effects) {
        let windows: Vec<UsageWindow> = ["primary", "secondary"]
            .into_iter()
            .filter_map(|key| {
                let w = &limits[key];
                let used = w["usedPercent"].as_f64()?;
                let name = w["windowDurationMins"]
                    .as_i64()
                    .and_then(window_of_minutes)
                    .unwrap_or_else(|| key.to_owned());
                Some(limits::window(name, used, w["resetsAt"].as_i64()))
            })
            .collect();
        if !windows.is_empty() && windows != self.windows {
            self.windows = windows.clone();
            fx.emit(ConnectionOutput::Usage(windows));
        }
    }

    fn interrupt(&mut self, fx: &mut Effects) {
        match (&self.thread, &self.turn) {
            (Some(thread), Some(turn)) => {
                let params = json!({ "threadId": thread, "turnId": turn });
                self.request(Request::Other, "turn/interrupt", params, fx);
            }
            _ => self.interrupt_waiting = true,
        }
    }
}

impl Protocol for CodexRpc {
    fn begin(&mut self, fx: &mut Effects) {
        let params = json!({
            "clientInfo": { "name": "x100", "title": null, "version": env!("CARGO_PKG_VERSION") },
            "capabilities": null,
        });
        self.request(Request::Initialize, "initialize", params, fx);
    }

    fn line(&mut self, line: &str, fx: &mut Effects) {
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            fx.emit(ConnectionOutput::Failed(Failure::StreamBroke));
            return;
        };
        match (message.get("id").is_some(), message.get("method").is_some()) {
            (true, true) => self.on_server_request(&message, fx),
            (true, false) => self.on_response(&message, fx),
            (false, true) => self.on_notification(&message, fx),
            (false, false) => {}
        }
    }

    fn wake(&mut self, fx: &mut Effects) {
        self.waking = false;
        let mut unshown: Vec<String> = self
            .deltas
            .iter()
            .filter(|(_, held)| held.unshown)
            .map(|(id, _)| id.clone())
            .collect();
        unshown.sort();
        for id in unshown {
            self.show(id, fx);
        }
    }

    fn reported(&mut self, report: &Reported, fx: &mut Effects) {
        if let Reported::Status {
            state: Status::Blocked(kind),
            message,
        } = report
            && kind == "auth"
        {
            fx.emit(ConnectionOutput::Failed(Failure::Error {
                detail: message
                    .clone()
                    .unwrap_or_else(|| "Codex asks for a login".into()),
                provider: Some(x100_core::harness::ProviderFailure::KeyRefused),
            }));
        }
    }

    fn steer(
        &mut self,
        items: Vec<InboxItemId>,
        text: String,
        fx: &mut Effects,
    ) -> Result<(), InputError> {
        let (Some(thread), Some(turn)) = (&self.thread, &self.turn) else {
            return Err(InputError::NotInTurn);
        };
        if self.phase != Some(Phase::Turn) || thread.is_empty() {
            return Err(InputError::NotInTurn);
        }
        let params = json!({
            "threadId": thread,
            "expectedTurnId": turn,
            "input": [{ "type": "text", "text": text, "text_elements": [] }],
        });
        self.request(
            Request::Steer {
                turn: self.turn_seq,
                items,
            },
            "turn/steer",
            params,
            fx,
        );
        Ok(())
    }

    fn input(&mut self, input: Input, fx: &mut Effects) -> Result<(), InputError> {
        let thread = self.thread.clone().unwrap_or_default();
        match input {
            Input::Turn(text) => {
                self.phase = Some(Phase::Turn);
                self.turn_seq += 1;
                let text = crate::protocol::turn_text(&mut self.pending_initial, text);
                let params = json!({
                    "threadId": thread,
                    "input": [{ "type": "text", "text": text, "text_elements": [] }],
                    "effort": self.effort,
                });
                self.request(Request::TurnStart(self.turn_seq), "turn/start", params, fx);
            }
            Input::Compact => {
                self.phase = Some(Phase::Compaction);
                let params = json!({ "threadId": thread });
                self.request(Request::Other, "thread/compact/start", params, fx);
            }
            Input::Interrupt => self.interrupt(fx),
            Input::Answer(PermissionId(id), decision) => {
                let Some(rpc_id) = self.approvals.remove(&id) else {
                    return Err(InputError::NoSuchRequest(PermissionId(id)));
                };
                let decision = match decision {
                    Decision::Allow => "accept",
                    Decision::Deny { .. } => "decline",
                };
                fx.send_json(
                    &json!({ "jsonrpc": "2.0", "id": rpc_id, "result": { "decision": decision } }),
                );
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::{CommandWrapper, SpawnHook, StallPolicy};
    use std::time::Duration;
    use x100_core::effort::Effort;
    use x100_core::harness::ModelName;
    use x100_core::run::Lease;

    fn request(n: u64) -> String {
        format!("codex:th-1:run_00000000000000000000000001/1:request:{n}")
    }

    fn rpc() -> CodexRpc {
        let spec = ConnectionSpec {
            lease: Lease::first(x100_core::id::RunId::from_u128(1)),
            model: ModelName("gpt-6-luna".into()),
            effort: Effort::Low,
            dir: "/work".into(),
            state: "/state".into(),
            wrap: CommandWrapper::identity(),
            expose: crate::Expose::nothing(),
            tmp: None,
            system_prompt: String::new(),
            initial_context: String::new(),
            tools: None,
            env: Vec::new(),
            stall: StallPolicy {
                silent: Duration::from_secs(60),
                while_tool_runs: Duration::from_secs(60),
                check_every: Duration::from_secs(60),
            },
            permissions: Permissions::AllowAll,
            on_spawn: SpawnHook::ignore(),
            login: None,
            resume: None,
            session_dir: None,
            long_cache: false,
            long_history: false,
            code_mode: false,
        };
        let mut rpc = CodexRpc::new(&spec, crate::codex::models()[3].levels[0].1, true);
        rpc.thread = Some("th-1".into());
        rpc
    }

    #[test]
    fn steering_is_bound_to_the_started_turn_and_only_confirmed_by_its_user_item() {
        let mut rpc = rpc();
        let mut fx = Effects::default();
        rpc.input(Input::Turn("start".into()), &mut fx).unwrap();
        assert_eq!(
            rpc.steer(vec![InboxItemId::from_u128(0)], "early".into(), &mut fx),
            Err(InputError::NotInTurn)
        );
        rpc.on_response(&json!({"id":1,"result":{"turn":{"id":"t1"}}}), &mut fx);
        assert_eq!(fx.emit, [ConnectionOutput::SteerReady(1)]);
        fx.emit.clear();
        rpc.steer(vec![InboxItemId::from_u128(1)], "first".into(), &mut fx)
            .unwrap();
        let request: Value = serde_json::from_str(&fx.send[1]).unwrap();
        assert_eq!(request["method"], "turn/steer");
        assert_eq!(
            request["params"],
            json!({
                "threadId": "th-1", "expectedTurnId": "t1",
                "input": [{"type": "text", "text": "first", "text_elements": []}],
            })
        );
        rpc.on_response(&json!({"id":2,"result":{"turnId":"t1"}}), &mut fx);
        let confirmed = |thread, turn| {
            json!({
                "method":"item/completed",
                "params":{"threadId":thread,"turnId":turn,"item":{
                    "type":"userMessage","id":"u1","content":[{"type":"text","text":"first"}]
                }}
            })
        };
        rpc.on_notification(&confirmed("th-2", "t1"), &mut fx);
        rpc.on_notification(&confirmed("th-1", "t0"), &mut fx);
        assert!(fx.emit.is_empty());
        rpc.on_notification(&confirmed("th-1", "t1"), &mut fx);
        assert!(
            matches!(fx.emit.as_slice(), [ConnectionOutput::Placed { output, .. }]
            if **output == ConnectionOutput::InputConfirmed("first".into()))
        );
        fx.emit.clear();
        rpc.steer(vec![InboxItemId::from_u128(2)], "second".into(), &mut fx)
            .unwrap();
        rpc.on_response(&json!({"id":3,"error":{"message":"turn ended"}}), &mut fx);
        assert!(matches!(fx.emit.as_slice(), [
            ConnectionOutput::SteerRefused { turn: 1, items },
            ConnectionOutput::Placed { output, .. }
        ] if items.as_slice() == [InboxItemId::from_u128(2)] && matches!(&**output, ConnectionOutput::Warning(_))));
        rpc.on_turn_completed(&json!({"id":"t1","status":"completed"}), &mut fx);
        assert_eq!(
            rpc.steer(vec![InboxItemId::from_u128(3)], "late".into(), &mut fx),
            Err(InputError::NotInTurn)
        );
        assert_eq!(fx.send.len(), 3);
    }

    #[test]
    fn an_early_user_item_is_confirmed_only_after_the_matching_start_response() {
        let mut rpc = rpc();
        let mut fx = Effects::default();
        rpc.input(Input::Turn("go".into()), &mut fx).unwrap();
        for turn in ["old", "current"] {
            rpc.on_notification(
                &json!({
                    "method": "item/completed",
                    "params": { "threadId": "th-1", "turnId": turn,
                        "item": { "type": "userMessage", "id": turn, "text": turn }
                    }
                }),
                &mut fx,
            );
        }
        assert!(fx.emit.is_empty());
        rpc.on_response(
            &json!({"id":1, "result":{"turn":{"id":"current"}}}),
            &mut fx,
        );
        assert!(matches!(fx.emit.as_slice(), [
            ConnectionOutput::Placed {output, ..}, ConnectionOutput::SteerReady(1)
        ] if **output == ConnectionOutput::InputConfirmed("current".into())));
    }

    #[test]
    fn out_of_order_replies_only_reoffer_the_explicitly_refused_batch() {
        let mut rpc = rpc();
        let mut fx = Effects::default();
        rpc.input(Input::Turn("go".into()), &mut fx).unwrap();
        rpc.on_response(&json!({"id":1, "result":{"turn":{"id":"t1"}}}), &mut fx);
        let ids = |n| vec![InboxItemId::from_u128(n), InboxItemId::from_u128(n + 1)];
        for n in [10, 20, 30] {
            rpc.steer(ids(n), "same text".into(), &mut fx).unwrap();
        }
        fx.emit.clear();
        rpc.on_response(&json!({"id":3, "error":{"message":"refused"}}), &mut fx);
        rpc.on_response(&json!({"id":2, "result":{"turnId":"t1"}}), &mut fx);
        rpc.on_response(&json!({"id":4, "error":null}), &mut fx);
        assert!(matches!(fx.emit.as_slice(), [
            ConnectionOutput::SteerRefused {turn:1, items}, ConnectionOutput::Placed { .. }
        ] if *items == ids(20)));
    }

    fn limits(used: u64) -> String {
        json!({ "jsonrpc": "2.0", "method": "account/rateLimits/updated", "params": { "rateLimits": {
            "limitId": "codex", "planType": "self_serve_business_prolite",
            "primary": { "resetsAt": 1794975976, "usedPercent": used, "windowDurationMins": 10080 },
            "secondary": null, "credits": { "balance": "0", "hasCredits": false, "unlimited": false },
        }}})
        .to_string()
    }

    fn reported(fx: &Effects) -> Vec<Vec<UsageWindow>> {
        fx.emit
            .iter()
            .filter_map(|o| match o {
                ConnectionOutput::Usage(w) => Some(w.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_windows_are_passed_on_when_they_change() {
        let mut rpc = rpc();
        let mut fx = Effects::default();
        rpc.line(&limits(9), &mut fx);
        rpc.line(&limits(9), &mut fx);
        rpc.line(&limits(91), &mut fx);
        let said = reported(&fx);
        assert_eq!(said.len(), 2, "{said:?}");
        assert_eq!(
            said[1],
            vec![UsageWindow {
                name: "7-day".into(),
                used: x100_core::money::Percent::new(91).unwrap(),
                resets_at: Some(x100_core::time::Timestamp::from_millis(1_794_975_976_000)),
                models: None,
            }]
        );
    }

    #[test]
    fn a_missing_code_mode_host_is_a_missing_program_and_the_models_words_are_not() {
        let recorded = include_str!("../../fixtures/failures/codex-code-mode-host-missing.jsonl");
        let mut rpc = rpc();
        let mut fx = Effects::default();
        rpc.line(recorded.trim(), &mut fx);
        let message: Value = serde_json::from_str(recorded.trim()).unwrap();
        let said = message["params"]["message"].as_str().unwrap();
        assert_eq!(
            fx.emit,
            vec![ConnectionOutput::Failed(Failure::Unusable {
                why: Blocked::ProgramMissing,
                detail: format!(
                    "Codex is blocked until you act: its code mode failed closed, so its model \
                     cannot reach x100's tools. Codex said: {said}"
                ),
            })]
        );
        let fallback = said.replace(
            "Code mode will fail closed; enable `features.code_mode_host` and install \
             `codex-code-mode-host`.",
            "Falling back to direct tools; enable `features.code_mode_host` and install \
             `codex-code-mode-host`.",
        );
        assert_ne!(fallback, said);
        let mut fx = Effects::default();
        rpc.line(
            &json!({ "method": "warning", "params": { "message": fallback } }).to_string(),
            &mut fx,
        );
        assert!(matches!(
            &fx.emit[0],
            ConnectionOutput::Placed { output, .. } if **output == ConnectionOutput::Warning(format!("Codex: {fallback}"))
        ));
        let words =
            include_str!("../../fixtures/failures/codex-code-mode-host-missing-model-text.txt");
        let mut fx = Effects::default();
        rpc.on_item(
            &json!({ "type": "agentMessage", "id": "m", "text": words.trim() }),
            true,
            &mut fx,
        );
        assert_eq!(
            fx.emit,
            vec![
                ConnectionOutput::ModelRequest.placed(None, Some(request(2))),
                ConnectionOutput::Text(words.trim().into())
                    .placed(None, Some("codex:th-1:item:m".into()))
            ]
        );
        let mut fx = Effects::default();
        rpc.line(
            &json!({ "method": "warning", "params": { "message": "Something else." } }).to_string(),
            &mut fx,
        );
        assert!(matches!(
            &fx.emit[0],
            ConnectionOutput::Placed { output, .. } if **output == ConnectionOutput::Warning("Codex: Something else.".into())
        ));
    }

    #[test]
    fn reasoning_captures_summary_and_plaintext_content_but_never_encrypted_blobs() {
        let mut rpc = rpc();
        let mut fx = Effects::default();
        rpc.on_item(
            &json!({ "type": "reasoning", "id": "r1",
                "summary": ["Looking at the schema.", "", "Then the writer."],
                "content": ["Checking index coverage."],
                "encrypted_content": "ENCRYPTED-BLOB-SECRET" }),
            true,
            &mut fx,
        );
        rpc.on_item(
            &json!({ "type": "reasoning", "id": "r2", "summary": [], "content": ["Plain content only."] }),
            true,
            &mut fx,
        );
        assert_eq!(
            fx.emit,
            vec![
                ConnectionOutput::ModelRequest.placed(None, Some(request(1))),
                ConnectionOutput::Thinking(
                    "Looking at the schema.\n\nThen the writer.\n\nChecking index coverage.".into()
                )
                .placed(None, Some("codex:th-1:item:r1".into())),
                ConnectionOutput::Thinking("Plain content only.".into())
                    .placed(None, Some("codex:th-1:item:r2".into())),
            ]
        );
        assert!(!format!("{:?}", fx.emit).contains("ENCRYPTED-BLOB"));
    }

    #[test]
    fn only_completed_image_views_and_successful_read_only_actions_record_files() {
        let mut rpc = rpc();
        let mut fx = Effects::default();
        let image = json!({ "type": "imageView", "id": "picture", "path": "/work/shot.png" });
        rpc.on_item(&image, false, &mut fx);
        assert!(!fx.emit.iter().any(|o| matches!(o, ConnectionOutput::Placed { output, .. } if matches!(**output, ConnectionOutput::ToolCall { .. }))));
        rpc.on_item(&image, true, &mut fx);
        let read = json!({ "type": "read", "path": "/work/notes.md", "name": "notes.md", "command": "cat notes.md" });
        let mut command = json!({ "type": "commandExecution", "id": "command", "status": "completed",
            "exitCode": 0, "command": "cat notes.md", "cwd": "/work", "commandActions": [read.clone()] });
        rpc.on_item(&command, true, &mut fx);
        command["exitCode"] = 1.into();
        rpc.on_item(&command, true, &mut fx);
        command["exitCode"] = 0.into();
        command["commandActions"] = json!([{ "type": "unknown", "command": "true" }, read]);
        rpc.on_item(&command, true, &mut fx);
        command["commandActions"] = json!([{ "type": "listFiles", "path": "/work" }]);
        rpc.on_item(&command, true, &mut fx);
        command["id"] = "two-reads".into();
        command["commandActions"] = json!([
            { "type": "read", "path": "/work/first.md" },
            { "type": "read", "path": "/work/second.md" },
        ]);
        rpc.on_item(&command, true, &mut fx);
        let tools: Vec<_> = fx
            .emit
            .iter()
            .filter_map(|out| match out {
                ConnectionOutput::Placed { output, .. } => match output.as_ref() {
                    ConnectionOutput::ToolCall { name, input, .. } => {
                        Some((name.as_str(), input["path"].as_str().unwrap()))
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect();
        assert_eq!(
            tools,
            [
                ("view_image", "/work/shot.png"),
                ("read_file", "/work/notes.md"),
                ("read_file", "/work/first.md"),
                ("read_file", "/work/second.md")
            ]
        );
        assert_eq!(
            fx.emit
                .iter()
                .filter(|out| matches!(out, ConnectionOutput::Placed { output, .. }
            if matches!(output.as_ref(), ConnectionOutput::ToolResult { is_error: false, .. })))
                .count(),
            4
        );
        rpc.on_item(
            &json!({ "type": "mcpToolCall", "id": "bad", "status": "completed",
            "result": { "isError": true, "content": [{ "type": "text", "text": "missing" }] } }),
            true,
            &mut fx,
        );
        assert!(
            matches!(fx.emit.last(), Some(ConnectionOutput::Placed { output, .. })
            if matches!(output.as_ref(), ConnectionOutput::ToolResult { is_error: true, .. }))
        );
    }

    #[test]
    fn deltas_compaction_commands_and_file_changes_emit_stable_sources() {
        let mut rpc = rpc();
        let mut fx = Effects::default();
        for line in [
            json!({ "method": "item/reasoning/summaryTextDelta", "params": { "itemId": "r9", "delta": "Step 1. " } }),
            json!({ "method": "item/reasoning/textDelta", "params": { "itemId": "r9", "delta": "Step 2." } }),
            json!({ "method": "item/completed", "params": { "item": { "type": "reasoning", "id": "r9", "summary": ["Step 1. Step 2."] } } }),
            json!({ "method": "item/agentMessage/delta", "params": { "itemId": "m9", "delta": "Hello " } }),
            json!({ "method": "item/agentMessage/delta", "params": { "itemId": "m9", "delta": "world" } }),
            json!({ "method": "item/completed", "params": { "item": { "type": "agentMessage", "id": "m9", "text": "Hello world" } } }),
            json!({ "method": "item/started", "params": { "item": { "type": "commandExecution", "id": "cmd1", "command": "cargo test", "cwd": "/work" } } }),
            json!({ "method": "item/completed", "params": { "item": { "type": "commandExecution", "id": "cmd1", "command": "cargo test", "cwd": "/work", "status": "completed", "exitCode": 0, "aggregatedOutput": "ok" } } }),
            json!({ "method": "item/started", "params": { "item": { "type": "fileChange", "id": "fc1", "changes": [{ "path": "a.rs" }] } } }),
            json!({ "method": "item/completed", "params": { "item": { "type": "fileChange", "id": "fc1", "status": "completed" } } }),
            json!({ "method": "thread/compacted", "params": { "turnId": "turn-1" } }),
            json!({ "method": "item/completed", "params": { "item": { "type": "userMessage", "id": "u1", "content": [{ "type": "text", "text": "steer text" }] } } }),
        ] {
            rpc.line(&line.to_string(), &mut fx);
        }
        let msg_states: Vec<_> = fx
            .emit
            .iter()
            .filter_map(|o| match o {
                ConnectionOutput::Placed {
                    source: Some(s),
                    streaming,
                    output,
                    ..
                } if s == "codex:th-1:item:m9" => Some((*streaming, (**output).clone())),
                _ => None,
            })
            .collect();
        assert_eq!(
            msg_states,
            vec![
                (true, ConnectionOutput::Text("Hello ".into())),
                (false, ConnectionOutput::Text("Hello world".into())),
            ]
        );
        assert!(fx.emit.iter().any(|o| matches!(
            o,
            ConnectionOutput::Placed { source: Some(s), streaming: false, output, .. }
                if s == "codex:th-1:item:cmd1"
                && matches!(**output, ConnectionOutput::Command { exit_code: Some(0), is_error: false, .. })
        )));
        assert!(fx.emit.iter().any(|o| matches!(
            o,
            ConnectionOutput::Placed { source: Some(s), streaming: false, output, .. }
                if s == "codex:th-1:item:fc1"
                && matches!(**output, ConnectionOutput::FileChange { is_error: false, .. })
        )));
        assert!(fx.emit.iter().any(|o| matches!(
            o,
            ConnectionOutput::Placed { source: Some(s), output, .. }
                if s == "codex:th-1:compact:turn-1"
                && matches!(**output, ConnectionOutput::CompactionBoundary(_))
        )));
        assert!(fx.emit.iter().any(|o| matches!(
            o,
            ConnectionOutput::Placed { source: Some(s), output, .. }
                if s == "codex:th-1:item:u1"
                && **output == ConnectionOutput::InputConfirmed("steer text".into())
        )));
    }

    #[test]
    fn a_long_stream_is_shown_at_its_first_delta_then_once_per_wake_not_once_per_delta() {
        let mut rpc = rpc();
        let mut fx = Effects::default();
        let started = json!({ "method": "item/started", "params": { "item": { "type": "commandExecution", "id": "c1", "command": "cargo test", "cwd": "/work" } } });
        rpc.line(&started.to_string(), &mut fx);
        let mut sent = String::new();
        for n in 0..2_000 {
            let line = format!("line {n}\n");
            sent.push_str(&line);
            let delta = json!({ "method": "item/commandExecution/outputDelta", "params": { "itemId": "c1", "delta": line } });
            rpc.line(&delta.to_string(), &mut fx);
            let text = json!({ "method": "item/agentMessage/delta", "params": { "itemId": "m1", "delta": "x" } });
            rpc.line(&text.to_string(), &mut fx);
        }
        let shown = |emit: &[ConnectionOutput]| -> Vec<(bool, String)> {
            emit.iter()
                .filter_map(|o| match o {
                    ConnectionOutput::Placed {
                        streaming, output, ..
                    } => match &**output {
                        ConnectionOutput::Command {
                            output: Some(out), ..
                        } => Some((*streaming, out.clone())),
                        ConnectionOutput::Text(text) => Some((*streaming, text.clone())),
                        _ => None,
                    },
                    _ => None,
                })
                .collect()
        };
        assert_eq!(
            shown(&fx.emit),
            [(true, "line 0\n".to_owned()), (true, "x".to_owned())],
            "4,000 deltas show only the first of each item until the wake"
        );
        assert_eq!(fx.wake_after, Some(SHOW_EVERY));

        let mut fx = Effects::default();
        rpc.wake(&mut fx);
        assert_eq!(
            shown(&fx.emit),
            [(true, sent.clone()), (true, "x".repeat(2_000))],
            "one wake shows each item once, with everything held"
        );
        let mut fx = Effects::default();
        rpc.wake(&mut fx);
        assert!(fx.emit.is_empty(), "nothing new, nothing shown");

        let mut fx = Effects::default();
        let done = json!({ "method": "item/completed", "params": { "item": { "type": "commandExecution", "id": "c1", "command": "cargo test", "cwd": "/work", "status": "completed", "exitCode": 0 } } });
        rpc.line(&done.to_string(), &mut fx);
        assert_eq!(shown(&fx.emit), [(false, sent)]);
    }

    #[test]
    fn a_sub_agent_call_is_a_call_and_its_answer_only() {
        let mut rpc = rpc();
        let mut fx = Effects::default();
        let item = json!({ "type": "collabAgentToolCall", "id": "c1", "tool": "spawnAgent",
            "prompt": "look", "model": "gpt-6-luna", "receiverThreadIds": ["th2"],
            "agentsStates": { "th2": { "status": "running" } }, "status": "inProgress" });
        rpc.on_item(&item, false, &mut fx);
        let mut done = item.clone();
        done["status"] = json!("completed");
        rpc.on_item(&done, true, &mut fx);
        assert!(matches!(
            &fx.emit[1],
            ConnectionOutput::Placed { source: Some(s), output, .. }
                if s == "codex:th-1:call:c1"
                && matches!(**output, ConnectionOutput::ToolCall { ref name, .. } if name == "spawnAgent")
        ));
        assert!(matches!(
            &fx.emit[2],
            ConnectionOutput::Placed { source: Some(s), output, .. }
                if s == "codex:th-1:result:c1"
                && matches!(**output, ConnectionOutput::ToolResult { is_error: false, .. })
        ));
        assert!(x100_core::thread::spawns_subagent("spawnAgent"));
    }

    #[test]
    fn a_turn_out_of_context_is_a_prompt_too_long_and_no_provider_failure() {
        let error: Value = serde_json::from_str(include_str!(
            "../../fixtures/failures/codex-context-window-exceeded.json"
        ))
        .unwrap();
        let mut rpc = rpc();
        let mut fx = Effects::default();
        rpc.line(&limits(100), &mut fx);
        rpc.on_turn_completed(&json!({ "status": "failed", "error": error }), &mut fx);
        assert_eq!(
            fx.emit.last(),
            Some(&ConnectionOutput::Failed(Failure::PromptTooLong {
                detail: error["message"].as_str().unwrap().into()
            }))
        );
    }

    #[test]
    fn a_turn_stopped_on_a_window_is_a_usage_limit_until_its_reset() {
        let mut rpc = rpc();
        let mut fx = Effects::default();
        rpc.line(&limits(100), &mut fx);
        rpc.on_turn_completed(
            &json!({ "status": "failed", "error": {
                "message": "You've hit your usage limit.",
                "codexErrorInfo": "usageLimitExceeded",
            }}),
            &mut fx,
        );
        let failed = fx.emit.iter().find_map(|o| match o {
            ConnectionOutput::Failed(Failure::Error { provider, .. }) => provider.clone(),
            _ => None,
        });
        assert_eq!(
            failed,
            Some(ProviderFailure::UsageLimit {
                said: "You've hit your usage limit.".into(),
                resets_at: Some(x100_core::time::Timestamp::from_millis(1_794_975_976_000)),
                backoff: None,
            })
        );
    }
}
