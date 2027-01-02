use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};
use x100_core::effort::Effort;
use x100_core::ledger::CostBasis;
use x100_core::money::{Price, Usage};
use x100_core::run::{ContextFill, Failure};
use x100_core::thread::{Partial, SubEnd, SubEvent, spawns_subagent};

use super::{VERSIONS, segment::Segment};
use crate::failure::{classify_antigravity, is_prompt_too_long, login_not_saved};
use crate::handle::InputError;
use crate::harness::{ConnectionSpec, ToolEndpoint};
use crate::limits::quota_notice;
use crate::output::{ConnectionOutput, Decision, PermissionId, PermissionRequest, Spent, TurnEnd};
use crate::protocol::{Effects, Input, Protocol, Ready};
use crate::source::Sources;

fn failed(detail: String) -> Failure {
    if is_prompt_too_long(&detail) {
        return Failure::PromptTooLong { detail };
    }
    match login_not_saved("Antigravity", "agy", &detail) {
        Some(said) => Failure::Error {
            detail: said,
            provider: Some(x100_core::harness::ProviderFailure::KeyRefused),
        },
        None => {
            let provider = classify_antigravity(None, &detail);
            Failure::Error { detail, provider }
        }
    }
}

const TOOLS_SERVER: &str = "x100";

const EXECUTOR_ERROR_MARKER: &str = "agent executor error:";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Request {
    Initialize,
    Authenticate,
    SessionNew,
    SessionResume,
    SetModel,
    SetEffort,
    Prompt,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Turn,
    Compaction,
}

struct PendingApproval {
    rpc_id: Value,
    allow_option: String,
    deny_option: String,
}

pub(crate) struct AntigravityAcp {
    system_prompt: String,
    pending_initial: Option<String>,
    model: String,
    effort: Effort,
    cwd: String,
    tools: Option<ToolEndpoint>,
    resume: Option<String>,
    api_key_auth: bool,
    price: Price,
    next_id: u64,
    requests: HashMap<u64, Request>,
    version: String,
    warnings: Vec<String>,
    session: Option<String>,
    thought_levels: Vec<String>,
    phase: Option<Phase>,
    turn_seq: u64,
    seg_seq: u64,
    sources: Sources,
    last_context: Option<ContextFill>,
    turn_error: Option<String>,
    turn_text: String,
    text_seg: Option<Segment>,
    thought_seg: Option<Segment>,
    seen_tools: HashSet<String>,
    subagent_calls: HashSet<String>,
    emitted_results: HashSet<String>,
    approvals: HashMap<String, PendingApproval>,
}

impl AntigravityAcp {
    pub(crate) fn new(spec: &ConnectionSpec, price: Price, api_key_auth: bool) -> Self {
        Self {
            system_prompt: spec.system_prompt.clone(),
            pending_initial: (!spec.initial_context.is_empty())
                .then(|| spec.initial_context.clone()),
            model: spec.model.0.clone(),
            effort: spec.effort,
            cwd: spec.dir.display().to_string(),
            tools: spec.tools.clone(),
            resume: spec.resume.clone(),
            api_key_auth,
            price,
            next_id: 0,
            requests: HashMap::new(),
            version: String::new(),
            warnings: Vec::new(),
            session: None,
            thought_levels: Vec::new(),
            phase: None,
            turn_seq: 0,
            seg_seq: 0,
            sources: Sources::new(spec.lease),
            last_context: None,
            turn_error: None,
            turn_text: String::new(),
            text_seg: None,
            thought_seg: None,
            seen_tools: HashSet::new(),
            subagent_calls: HashSet::new(),
            emitted_results: HashSet::new(),
            approvals: HashMap::new(),
        }
    }

    fn scope(&self) -> String {
        format!("acp:{}", self.session.as_deref().unwrap_or("default"))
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

    fn mcp_servers(&self) -> Value {
        match &self.tools {
            Some(tools) => json!([{
                "type": "http",
                "name": TOOLS_SERVER,
                "url": tools.url,
                "headers": [{
                    "name": "Authorization",
                    "value": format!("Bearer {}", tools.token),
                }],
            }]),
            None => json!([]),
        }
    }

    fn session_meta(&self, with_system_prompt: bool) -> Value {
        let mut antigravity = serde_json::Map::new();
        if self.tools.is_some() {
            antigravity.insert("eagerMcpServers".into(), json!([TOOLS_SERVER]));
        }
        if with_system_prompt && !self.system_prompt.is_empty() {
            antigravity.insert(
                "systemPrompt".into(),
                json!({ "append": self.system_prompt }),
            );
        }
        json!({ "antigravity": antigravity })
    }

    fn open_session(&mut self, fx: &mut Effects) {
        let mcp = self.mcp_servers();
        if let Some(session_id) = self.resume.clone() {
            let params = json!({
                "sessionId": session_id,
                "cwd": self.cwd,
                "mcpServers": mcp,
                "_meta": self.session_meta(false),
            });
            self.request(Request::SessionResume, "session/resume", params, fx);
            return;
        }
        let params = json!({
            "cwd": self.cwd,
            "mcpServers": mcp,
            "_meta": self.session_meta(true),
        });
        self.request(Request::SessionNew, "session/new", params, fx);
    }

    fn record_thought_levels(&mut self, result: &Value) {
        let Some(options) = result["configOptions"].as_array() else {
            return;
        };
        let Some(thought) = options
            .iter()
            .find(|opt| opt["id"].as_str() == Some("thought_level"))
        else {
            return;
        };
        if let Some(values) = thought["options"].as_array() {
            self.thought_levels = values
                .iter()
                .filter_map(|v| v["value"].as_str().map(str::to_owned))
                .collect();
        }
    }

    fn chosen_thought_level(&self) -> &'static str {
        match self.effort {
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
            Effort::Max => {
                if self.thought_levels.is_empty()
                    || self.thought_levels.iter().any(|v| v == "xhigh")
                {
                    "xhigh"
                } else {
                    "high"
                }
            }
        }
    }

    fn set_model(&mut self, fx: &mut Effects) {
        let session_id = self.session.clone().unwrap_or_default();
        self.request(
            Request::SetModel,
            "session/set_config_option",
            json!({
                "sessionId": session_id,
                "configId": "model",
                "value": self.model,
            }),
            fx,
        );
    }

    fn set_effort(&mut self, fx: &mut Effects) {
        let session_id = self.session.clone().unwrap_or_default();
        let value = self.chosen_thought_level();
        self.request(
            Request::SetEffort,
            "session/set_config_option",
            json!({
                "sessionId": session_id,
                "configId": "thought_level",
                "value": value,
            }),
            fx,
        );
    }

    fn ready(&mut self, fx: &mut Effects) {
        fx.started = Some(Ok(Ready {
            version: self.version.clone(),
            warnings: std::mem::take(&mut self.warnings),
            session: self.session.clone(),
        }));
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
                let version = result["agentInfo"]["version"].as_str().unwrap_or_default();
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
                if self.api_key_auth {
                    self.request(
                        Request::Authenticate,
                        "authenticate",
                        json!({ "methodId": "gemini-api-key" }),
                        fx,
                    );
                } else {
                    self.open_session(fx);
                }
            }
            (Request::Authenticate, None) => self.open_session(fx),
            (Request::SessionNew | Request::SessionResume, None) => {
                self.session = result["sessionId"]
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| self.resume.clone());
                self.record_thought_levels(result);
                self.set_model(fx);
            }
            (Request::SetModel, None) => {
                self.record_thought_levels(result);
                self.set_effort(fx);
            }
            (Request::SetEffort, None) => self.ready(fx),
            (Request::SetEffort, Some(error)) => {
                self.warnings
                    .push(format!("Antigravity did not set thought_level: {error}"));
                self.ready(fx);
            }
            (
                Request::Initialize
                | Request::Authenticate
                | Request::SessionNew
                | Request::SessionResume
                | Request::SetModel,
                Some(error),
            ) => {
                fx.started = Some(Err(format!("Antigravity refused to start: {error}")));
            }
            (Request::Prompt, Some(error)) => {
                self.flush_thought(fx);
                self.flush_text(fx);
                self.phase = None;
                self.turn_error = None;
                let detail = error["message"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| error.to_string());
                fx.emit(ConnectionOutput::Failed(failed(detail)));
            }
            (Request::Prompt, None) => self.on_prompt_completed(result, fx),
            (Request::Other, Some(error)) => {
                let source = self.next_source("rpc_error");
                fx.emit(
                    ConnectionOutput::Warning(format!(
                        "Antigravity answered with an error: {error}"
                    ))
                    .placed(None, Some(source)),
                );
            }
            (Request::Other, None) => {}
        }
    }

    fn flush_thought(&mut self, fx: &mut Effects) {
        if let Some(seg) = self.thought_seg.take()
            && !seg.text.trim().is_empty()
        {
            fx.emit(ConnectionOutput::Thinking(seg.text).placed(None, Some(seg.source)));
        }
    }

    fn flush_text(&mut self, fx: &mut Effects) {
        if let Some(seg) = self.text_seg.take()
            && !seg.text.is_empty()
        {
            fx.emit(ConnectionOutput::Text(seg.text).placed(None, Some(seg.source)));
        }
    }

    fn on_prompt_completed(&mut self, result: &Value, fx: &mut Effects) {
        self.flush_thought(fx);
        self.flush_text(fx);
        let phase = self.phase.take();
        let usage = extract_usage(&result["usage"]);
        let cost = self.price.cost(&usage);
        let usage_source = Some(
            self.sources
                .of_lease(&self.scope(), &format!("usage:t{}", self.turn_seq)),
        );
        fx.emit(
            ConnectionOutput::Spent(Spent {
                usage,
                cost,
                basis: CostBasis::Listed,
            })
            .placed(None, usage_source),
        );
        if let Some(detail) = self.turn_error.take() {
            fx.emit(ConnectionOutput::Failed(failed(detail)));
            return;
        }
        let said = std::mem::take(&mut self.turn_text);
        if quota_notice(&said) {
            let said = said.trim().to_owned();
            fx.emit(ConnectionOutput::Failed(Failure::Error {
                detail: said.clone(),
                provider: Some(x100_core::harness::ProviderFailure::UsageLimit {
                    said,
                    resets_at: None,
                    backoff: None,
                }),
            }));
            return;
        }
        match result["stopReason"].as_str() {
            Some("cancelled") => fx.emit(ConnectionOutput::TurnEnded(TurnEnd::Interrupted)),
            _ if phase == Some(Phase::Compaction) => {
                if let Some(ctx) = self.last_context.take() {
                    fx.emit(ConnectionOutput::Context(ctx));
                }
                fx.emit(ConnectionOutput::Compacted);
            }
            _ => {
                if let Some(ctx) = self.last_context.take() {
                    fx.emit(ConnectionOutput::Context(ctx));
                }
                fx.emit(ConnectionOutput::TurnEnded(TurnEnd::Completed));
            }
        }
    }

    fn on_notification(&mut self, message: &Value, fx: &mut Effects) {
        if message["method"].as_str() != Some("session/update") {
            return;
        }
        let update = &message["params"]["update"];
        let kind = update["sessionUpdate"].as_str();
        let thought = self.thought_seg.is_some();
        if kind != Some("agent_thought_chunk") {
            self.flush_thought(fx);
        }
        if self
            .text_seg
            .as_ref()
            .is_some_and(|said| said.ends_at(update, thought))
        {
            self.flush_text(fx);
        }
        match kind {
            Some("agent_thought_chunk") => {
                let content = &update["content"];
                if content["type"].as_str() == Some("text")
                    && let Some(text) = content["text"].as_str()
                    && !text.is_empty()
                {
                    if self.thought_seg.is_none() {
                        self.seg_seq += 1;
                        let source = format!(
                            "{}:t{}:thought:{}",
                            self.scope(),
                            self.turn_seq,
                            self.seg_seq
                        );
                        self.thought_seg = Some(Segment {
                            source,
                            text: String::new(),
                        });
                    }
                    let seg = self.thought_seg.as_mut().expect("set above");
                    seg.text.push_str(text);
                    if !seg.text.trim().is_empty() {
                        fx.emit(
                            ConnectionOutput::Thinking(seg.text.clone()).placed_streaming(
                                None,
                                Some(seg.source.clone()),
                                true,
                            ),
                        );
                    }
                }
            }
            Some("agent_message_chunk") => {
                let content = &update["content"];
                if content["type"].as_str() == Some("text")
                    && let Some(text) = content["text"].as_str()
                {
                    if text.contains(EXECUTOR_ERROR_MARKER) {
                        self.turn_error = Some(text.trim().to_owned());
                    } else if !text.is_empty() {
                        self.turn_text.push_str(text);
                        if self.text_seg.is_none() {
                            self.seg_seq += 1;
                            let source = format!(
                                "{}:t{}:text:{}",
                                self.scope(),
                                self.turn_seq,
                                self.seg_seq
                            );
                            self.text_seg = Some(Segment {
                                source,
                                text: String::new(),
                            });
                        }
                        let seg = self.text_seg.as_mut().expect("set above");
                        seg.text.push_str(text);
                        fx.emit(ConnectionOutput::Text(seg.text.clone()).placed_streaming(
                            None,
                            Some(seg.source.clone()),
                            true,
                        ));
                    }
                }
            }
            Some("user_message_chunk" | "user_message") => {
                let text = update["content"]["text"]
                    .as_str()
                    .or_else(|| update["text"].as_str());
                if let Some(text) = text.filter(|t| !t.is_empty()) {
                    let source = self.next_source("input");
                    fx.emit(
                        ConnectionOutput::InputConfirmed(text.to_owned())
                            .placed(None, Some(source)),
                    );
                }
            }
            Some("tool_call") => {
                let id = update["toolCallId"].as_str().unwrap_or_default().to_owned();
                if !id.is_empty() && !self.seen_tools.insert(id.clone()) {
                    return;
                }
                let name = tool_name(update);
                let input = tool_input(update);
                let source = (!id.is_empty()).then(|| format!("{}:call:{id}", self.scope()));
                fx.emit(
                    ConnectionOutput::ToolCall {
                        id: id.clone(),
                        name: name.clone(),
                        input: input.clone(),
                    }
                    .placed(None, source),
                );
                if spawns_subagent(&name) && !id.is_empty() {
                    self.subagent_calls.insert(id.clone());
                    let scope = self.scope();
                    fx.emit(
                        ConnectionOutput::Subagent {
                            call: id.clone(),
                            event: SubEvent::Started {
                                kind: input["TypeName"]
                                    .as_str()
                                    .or_else(|| input["subagent_type"].as_str())
                                    .map(str::to_owned),
                                description: input["Role"]
                                    .as_str()
                                    .or_else(|| input["description"].as_str())
                                    .map(str::to_owned),
                                model: input["Model"]
                                    .as_str()
                                    .or_else(|| input["model"].as_str())
                                    .map(str::to_owned),
                                agent: None,
                            },
                        }
                        .placed(None, Some(format!("{scope}:sub:{id}:started"))),
                    );
                    fx.emit(
                        ConnectionOutput::Subagent {
                            call: id.clone(),
                            event: SubEvent::Partial {
                                why: Partial::SummaryOnly,
                            },
                        }
                        .placed(None, Some(format!("{scope}:sub:{id}:partial"))),
                    );
                }
                self.on_tool_result(update, fx);
            }
            Some("tool_call_update") => self.on_tool_result(update, fx),
            Some("usage_update") => {
                if let (Some(used), Some(window)) =
                    (update["used"].as_u64(), update["size"].as_u64())
                    && window > 0
                {
                    self.last_context = Some(ContextFill { used, window });
                }
            }
            Some("compaction" | "context_compacted" | "history_compacted") => {
                let detail = update["summary"]
                    .as_str()
                    .or_else(|| update["message"].as_str())
                    .unwrap_or("context compacted")
                    .to_owned();
                let source = self.next_source("compact");
                fx.emit(ConnectionOutput::CompactionBoundary(detail).placed(None, Some(source)));
            }
            Some("config_option_update" | "model_update") => {
                let model = update["model"]
                    .as_str()
                    .or_else(|| {
                        (update["configId"].as_str() == Some("model"))
                            .then(|| update["value"].as_str())
                            .flatten()
                    })
                    .map(str::to_owned);
                let effort = update["thoughtLevel"]
                    .as_str()
                    .or_else(|| {
                        (update["configId"].as_str() == Some("thought_level"))
                            .then(|| update["value"].as_str())
                            .flatten()
                    })
                    .map(str::to_owned);
                if model.is_some() || effort.is_some() {
                    if let Some(m) = &model {
                        self.model = m.clone();
                    }
                    let source = self.next_source("model");
                    fx.emit(
                        ConnectionOutput::ModelChanged {
                            model: model.unwrap_or_else(|| self.model.clone()),
                            effort,
                        }
                        .placed(None, Some(source)),
                    );
                }
            }
            Some("warning" | "error") => {
                let detail = update["message"]
                    .as_str()
                    .or_else(|| update["detail"].as_str())
                    .map(str::to_owned)
                    .unwrap_or_else(|| update.to_string());
                let source = self.next_source("warning");
                fx.emit(
                    ConnectionOutput::Warning(format!("Antigravity: {detail}"))
                        .placed(None, Some(source)),
                );
            }
            _ => {}
        }
    }

    fn on_tool_result(&mut self, update: &Value, fx: &mut Effects) {
        let status = update["status"].as_str();
        if !matches!(status, Some("completed" | "failed")) {
            return;
        }
        let id = update["toolCallId"].as_str().unwrap_or_default().to_owned();
        if !id.is_empty() && !self.emitted_results.insert(id.clone()) {
            return;
        }
        let output = tool_result_text(update);
        let is_error = status == Some("failed");
        let source = (!id.is_empty()).then(|| format!("{}:result:{id}", self.scope()));
        fx.emit(
            ConnectionOutput::ToolResult {
                id: id.clone(),
                output: output.clone(),
                is_error,
            }
            .placed(None, source),
        );
        if self.subagent_calls.remove(&id) {
            let how = if is_error {
                SubEnd::Failed { detail: output }
            } else {
                SubEnd::Completed {
                    summary: (!output.is_empty()).then_some(output),
                }
            };
            let source = Some(format!("{}:sub:{id}:ended", self.scope()));
            fx.emit(
                ConnectionOutput::Subagent {
                    call: id,
                    event: SubEvent::Ended { how },
                }
                .placed(None, source),
            );
        }
    }

    fn on_server_request(&mut self, message: &Value, fx: &mut Effects) {
        let id = message["id"].clone();
        if message["method"].as_str() != Some("session/request_permission") {
            fx.send_json(&json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {
                    "code": -32601,
                    "message": format!("x100 does not handle {:?}", message["method"].as_str()),
                },
            }));
            return;
        }
        let params = &message["params"];
        let call = &params["toolCall"];
        let tool = tool_name(call);
        let input = tool_input(call);
        let (allow_option, deny_option) = permission_options(&params["options"]);

        if self.tools.is_some() && is_x100_mcp_tool(&tool) {
            fx.send_json(&permission_reply(&id, &allow_option));
            return;
        }

        let ours = format!("acp-{id}");
        self.approvals.insert(
            ours.clone(),
            PendingApproval {
                rpc_id: id,
                allow_option,
                deny_option,
            },
        );
        fx.emit(ConnectionOutput::PermissionRequest(PermissionRequest {
            id: PermissionId(ours),
            tool,
            input,
        }));
    }
}

impl Protocol for AntigravityAcp {
    fn begin(&mut self, fx: &mut Effects) {
        self.request(
            Request::Initialize,
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientCapabilities": {},
            }),
            fx,
        );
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

    fn input(&mut self, input: Input, fx: &mut Effects) -> Result<(), InputError> {
        let session_id = self.session.clone().unwrap_or_default();
        match input {
            Input::Turn(text) => {
                self.phase = Some(Phase::Turn);
                self.turn_seq += 1;
                self.seg_seq = 0;
                self.turn_error = None;
                self.turn_text.clear();
                self.text_seg = None;
                self.thought_seg = None;
                self.seen_tools.clear();
                self.subagent_calls.clear();
                self.emitted_results.clear();
                let text = crate::protocol::turn_text(&mut self.pending_initial, text);
                self.request(
                    Request::Prompt,
                    "session/prompt",
                    json!({
                        "sessionId": session_id,
                        "prompt": [{ "type": "text", "text": text }],
                    }),
                    fx,
                );
            }
            Input::Compact => {
                self.phase = Some(Phase::Compaction);
                self.turn_seq += 1;
                self.seg_seq = 0;
                self.turn_error = None;
                self.turn_text.clear();
                self.text_seg = None;
                self.thought_seg = None;
                self.seen_tools.clear();
                self.subagent_calls.clear();
                self.emitted_results.clear();
                self.request(
                    Request::Prompt,
                    "session/prompt",
                    json!({
                        "sessionId": session_id,
                        "prompt": [{ "type": "text", "text": "/compact" }],
                    }),
                    fx,
                );
            }
            Input::Interrupt => {
                fx.send_json(&json!({
                    "jsonrpc": "2.0",
                    "method": "session/cancel",
                    "params": { "sessionId": session_id },
                }));
            }
            Input::Answer(PermissionId(id), decision) => {
                let Some(pending) = self.approvals.remove(&id) else {
                    return Err(InputError::NoSuchRequest(PermissionId(id)));
                };
                let option = match decision {
                    Decision::Allow => pending.allow_option,
                    Decision::Deny { .. } => pending.deny_option,
                };
                fx.send_json(&permission_reply(&pending.rpc_id, &option));
            }
        }
        Ok(())
    }
}

fn extract_usage(u: &Value) -> Usage {
    let n = |k: &str| u[k].as_u64().unwrap_or(0);
    Usage {
        input: n("inputTokens"),
        output: n("outputTokens").saturating_add(n("thoughtTokens")),
        cache_read: n("cachedReadTokens"),
        cache_write_short: n("cachedWriteTokens"),
        cache_write_long: 0,
    }
}

fn tool_name(obj: &Value) -> String {
    obj["name"]
        .as_str()
        .or_else(|| obj["title"].as_str())
        .unwrap_or("tool")
        .to_owned()
}

fn tool_input(obj: &Value) -> Value {
    if !obj["args"].is_null() {
        obj["args"].clone()
    } else if !obj["rawInput"].is_null() {
        obj["rawInput"].clone()
    } else {
        json!({})
    }
}

fn tool_result_text(update: &Value) -> String {
    if let Some(items) = update["content"].as_array() {
        let mut parts = Vec::new();
        for item in items {
            if let Some(text) = item["content"]["text"].as_str() {
                parts.push(text.to_owned());
            } else if let Some(text) = item["text"].as_str() {
                parts.push(text.to_owned());
            }
        }
        if !parts.is_empty() {
            return parts.join("\n");
        }
    }
    if let Some(text) = update["rawOutput"].as_str() {
        return text.to_owned();
    }
    if !update["rawOutput"].is_null() {
        return update["rawOutput"].to_string();
    }
    update["status"].as_str().unwrap_or_default().to_owned()
}

fn permission_options(options: &Value) -> (String, String) {
    let mut allow = None;
    let mut deny = None;
    if let Some(list) = options.as_array() {
        for opt in list {
            let Some(id) = opt["optionId"].as_str() else {
                continue;
            };
            let kind = opt["kind"].as_str().unwrap_or_default();
            if allow.is_none() && kind.starts_with("allow") {
                allow = Some(id.to_owned());
            } else if deny.is_none() && kind.starts_with("reject") {
                deny = Some(id.to_owned());
            }
        }
    }
    (
        allow.unwrap_or_else(|| "allow".into()),
        deny.unwrap_or_else(|| "deny".into()),
    )
}

fn permission_reply(rpc_id: &Value, option_id: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": rpc_id,
        "result": {
            "outcome": {
                "outcome": "selected",
                "optionId": option_id,
            }
        }
    })
}

fn is_x100_mcp_tool(name: &str) -> bool {
    name.starts_with(&format!("mcp_{TOOLS_SERVER}_"))
        || name.starts_with(&format!("mcp__{TOOLS_SERVER}__"))
        || name.starts_with(&format!("{TOOLS_SERVER}/"))
        || name.starts_with(&format!("{TOOLS_SERVER}:"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::{CommandWrapper, Permissions, SpawnHook, StallPolicy};
    use std::time::Duration;
    use x100_core::harness::{ModelName, ProviderFailure};
    use x100_core::run::Lease;

    fn test_spec(effort: Effort) -> ConnectionSpec {
        ConnectionSpec {
            lease: Lease::first(x100_core::id::RunId::from_u128(1)),
            model: ModelName("gemini-3.8-flash".into()),
            effort,
            dir: "/work".into(),
            state: "/state".into(),
            wrap: CommandWrapper::identity(),
            expose: crate::Expose::nothing(),
            tmp: None,
            system_prompt: "STATIC-START-PACK".into(),
            initial_context: "VOLATILE-INIT".into(),
            tools: Some(ToolEndpoint {
                url: "http://127.0.0.1:9000/mcp".into(),
                token: "tok-1".into(),
            }),
            env: Vec::new(),
            stall: StallPolicy {
                silent: Duration::from_secs(60),
                while_tool_runs: Duration::from_secs(60),
                check_every: Duration::from_secs(60),
            },
            permissions: Permissions::AskDaemon,
            on_spawn: SpawnHook::ignore(),
            login: None,
            resume: None,
            session_dir: None,
            long_cache: false,
            long_history: false,
            code_mode: false,
        }
    }

    fn price() -> Price {
        crate::antigravity::models()[2].levels[0].1
    }

    fn sent_json(fx: &Effects) -> Vec<Value> {
        fx.send
            .iter()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    #[test]
    fn handshake_authenticates_creates_session_and_clamps_max_effort_when_xhigh_absent() {
        let mut p = AntigravityAcp::new(&test_spec(Effort::Max), price(), true);
        let mut fx = Effects::default();
        p.begin(&mut fx);
        assert_eq!(sent_json(&fx)[0]["method"], "initialize");

        fx.send.clear();
        p.line(
            &json!({
                "jsonrpc": "2.0", "id": 1,
                "result": { "protocolVersion": 1, "agentInfo": { "name": "antigravity", "version": "1.5.26" } }
            })
            .to_string(),
            &mut fx,
        );
        assert_eq!(sent_json(&fx)[0]["method"], "authenticate");
        assert_eq!(sent_json(&fx)[0]["params"]["methodId"], "gemini-api-key");

        fx.send.clear();
        p.line(
            &json!({ "jsonrpc": "2.0", "id": 2, "result": {} }).to_string(),
            &mut fx,
        );
        let snew = &sent_json(&fx)[0];
        assert_eq!(snew["method"], "session/new");
        assert_eq!(
            snew["params"]["_meta"]["antigravity"]["systemPrompt"]["append"],
            "STATIC-START-PACK"
        );
        assert_eq!(snew["params"]["mcpServers"][0]["name"], "x100");
        assert_eq!(
            snew["params"]["_meta"]["antigravity"]["eagerMcpServers"],
            json!(["x100"])
        );

        fx.send.clear();
        p.line(
            &json!({
                "jsonrpc": "2.0", "id": 3,
                "result": {
                    "sessionId": "sess-1",
                    "configOptions": [
                        { "id": "thought_level", "options": [{"value": "low"}, {"value": "medium"}, {"value": "high"}] }
                    ]
                }
            })
            .to_string(),
            &mut fx,
        );
        assert_eq!(sent_json(&fx)[0]["method"], "session/set_config_option");
        assert_eq!(sent_json(&fx)[0]["params"]["configId"], "model");
        assert_eq!(sent_json(&fx)[0]["params"]["value"], "gemini-3.8-flash");

        fx.send.clear();
        p.line(
            &json!({
                "jsonrpc": "2.0", "id": 4,
                "result": {
                    "configOptions": [
                        { "id": "thought_level", "options": [{"value": "low"}, {"value": "medium"}, {"value": "high"}] }
                    ]
                }
            })
            .to_string(),
            &mut fx,
        );
        assert_eq!(sent_json(&fx)[0]["params"]["configId"], "thought_level");
        assert_eq!(sent_json(&fx)[0]["params"]["value"], "high");

        p.line(
            &json!({ "jsonrpc": "2.0", "id": 5, "result": {} }).to_string(),
            &mut fx,
        );
        let ready = fx.started.unwrap().unwrap();
        assert_eq!(ready.version, "1.5.26");
        assert_eq!(ready.session.as_deref(), Some("sess-1"));
    }

    #[test]
    fn a_tool_call_that_comes_already_completed_has_its_result() {
        let mut p = AntigravityAcp::new(&test_spec(Effort::Low), price(), false);
        p.session = Some("sess-1".into());
        let mut fx = Effects::default();
        p.input(Input::Turn("hello".into()), &mut fx).unwrap();
        let completed = json!({
            "jsonrpc": "2.0", "method": "session/update",
            "params": { "update": {
                "sessionUpdate": "tool_call",
                "toolCallId": "call_1",
                "name": "write_file",
                "args": { "Path": "a.txt", "Content": "hi\n" },
                "status": "completed",
                "kind": "edit",
                "rawOutput": {},
                "content": [{ "type": "diff", "path": "a.txt", "newText": "hi\n" }]
            }}
        });
        p.line(&completed.to_string(), &mut fx);
        let results = |fx: &Effects| {
            fx.emit
                .iter()
                .filter(|o| {
                    matches!(
                        o,
                        ConnectionOutput::Placed { output, .. }
                            if matches!(**output, ConnectionOutput::ToolResult { ref id, is_error: false, .. } if id == "call_1")
                    )
                })
                .count()
        };
        assert_eq!(results(&fx), 1, "{:?}", fx.emit);
        p.line(
            &json!({
                "jsonrpc": "2.0", "method": "session/update",
                "params": { "update": {
                    "sessionUpdate": "tool_call_update",
                    "toolCallId": "call_1",
                    "status": "completed"
                }}
            })
            .to_string(),
            &mut fx,
        );
        assert!(
            matches!(
                &fx.emit[0],
                ConnectionOutput::Placed { source: Some(s), output, .. }
                    if s == "acp:sess-1:call:call_1"
                    && matches!(**output, ConnectionOutput::ToolCall { ref id, ref name, .. } if id == "call_1" && name == "write_file")
            ),
            "{:?}",
            fx.emit
        );
        assert_eq!(results(&fx), 1, "{:?}", fx.emit);
    }

    #[test]
    fn thought_and_text_chunks_upsert_under_stable_segment_sources_without_per_chunk_rows() {
        let mut p = AntigravityAcp::new(&test_spec(Effort::Low), price(), false);
        p.session = Some("sess-1".into());
        let mut fx = Effects::default();
        p.input(Input::Turn("hello".into()), &mut fx).unwrap();
        let update = |kind: &str, text: &str| {
            json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "update": {
                "sessionUpdate": kind, "content": { "type": "text", "text": text } } } })
            .to_string()
        };
        for chunk in ["Check the ", "schema first."] {
            p.line(&update("agent_thought_chunk", chunk), &mut fx);
        }
        for chunk in ["All ", "done."] {
            p.line(&update("agent_message_chunk", chunk), &mut fx);
        }
        p.line(
            &json!({ "jsonrpc": "2.0", "id": 1, "result": { "stopReason": "end_turn",
                "usage": { "inputTokens": 1, "outputTokens": 1 } } })
            .to_string(),
            &mut fx,
        );
        let thoughts: Vec<_> = fx
            .emit
            .iter()
            .filter_map(|o| match o {
                ConnectionOutput::Placed {
                    source: Some(s),
                    streaming,
                    output,
                    ..
                } if matches!(**output, ConnectionOutput::Thinking(_)) => {
                    Some((s.clone(), *streaming, (**output).clone()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            thoughts,
            vec![
                (
                    "acp:sess-1:t1:thought:1".into(),
                    true,
                    ConnectionOutput::Thinking("Check the ".into())
                ),
                (
                    "acp:sess-1:t1:thought:1".into(),
                    true,
                    ConnectionOutput::Thinking("Check the schema first.".into())
                ),
                (
                    "acp:sess-1:t1:thought:1".into(),
                    false,
                    ConnectionOutput::Thinking("Check the schema first.".into())
                ),
            ]
        );
        let texts: Vec<_> = fx
            .emit
            .iter()
            .filter_map(|o| match o {
                ConnectionOutput::Placed {
                    source: Some(s),
                    streaming,
                    output,
                    ..
                } if matches!(**output, ConnectionOutput::Text(_)) => {
                    Some((s.clone(), *streaming, (**output).clone()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            texts,
            vec![
                (
                    "acp:sess-1:t1:text:2".into(),
                    true,
                    ConnectionOutput::Text("All ".into())
                ),
                (
                    "acp:sess-1:t1:text:2".into(),
                    true,
                    ConnectionOutput::Text("All done.".into())
                ),
                (
                    "acp:sess-1:t1:text:2".into(),
                    false,
                    ConnectionOutput::Text("All done.".into())
                ),
            ]
        );
    }

    #[test]
    fn subagent_calls_compaction_and_model_updates_emit_structured_items() {
        let mut p = AntigravityAcp::new(&test_spec(Effort::Low), price(), false);
        p.session = Some("sess-1".into());
        let mut fx = Effects::default();
        p.input(Input::Turn("go".into()), &mut fx).unwrap();
        for msg in [
            json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "update": {
                "sessionUpdate": "tool_call", "toolCallId": "sub_1", "name": "invoke_subagent",
                "args": { "TypeName": "research", "Role": "Explore code", "Model": "flash" }
            }}}),
            json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "update": {
                "sessionUpdate": "tool_call_update", "toolCallId": "sub_1", "status": "completed",
                "content": [{ "type": "text", "text": "found 3 files" }]
            }}}),
            json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "update": {
                "sessionUpdate": "compaction", "summary": "trimmed old turns"
            }}}),
            json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "update": {
                "sessionUpdate": "config_option_update", "configId": "model", "value": "gemini-4-neon"
            }}}),
            json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "update": {
                "sessionUpdate": "warning", "message": "slow response"
            }}}),
        ] {
            p.line(&msg.to_string(), &mut fx);
        }
        assert!(fx.emit.iter().any(|o| matches!(
            o,
            ConnectionOutput::Placed { output, .. }
                if matches!(**output, ConnectionOutput::Subagent { ref call, event: SubEvent::Started { .. } } if call == "sub_1")
        )));
        assert!(fx.emit.iter().any(|o| matches!(
            o,
            ConnectionOutput::Placed { output, .. }
                if matches!(**output, ConnectionOutput::Subagent { ref call, event: SubEvent::Partial { why: Partial::SummaryOnly } } if call == "sub_1")
        )));
        assert!(fx.emit.iter().any(|o| matches!(
            o,
            ConnectionOutput::Placed { output, .. }
                if matches!(**output, ConnectionOutput::Subagent { ref call, event: SubEvent::Ended { how: SubEnd::Completed { summary: Some(ref s) } } } if call == "sub_1" && s == "found 3 files")
        )));
        assert!(fx.emit.iter().any(|o| matches!(
            o,
            ConnectionOutput::Placed { output, .. }
                if matches!(**output, ConnectionOutput::CompactionBoundary(ref d) if d == "trimmed old turns")
        )));
        assert!(fx.emit.iter().any(|o| matches!(
            o,
            ConnectionOutput::Placed { output, .. }
                if matches!(**output, ConnectionOutput::ModelChanged { ref model, .. } if model == "gemini-4-neon")
        )));
        assert!(fx.emit.iter().any(|o| matches!(
            o,
            ConnectionOutput::Placed { output, .. }
                if matches!(**output, ConnectionOutput::Warning(ref w) if w.contains("slow response"))
        )));
    }

    #[test]
    fn turn_streams_text_tools_usage_context_and_executor_errors() {
        let mut p = AntigravityAcp::new(&test_spec(Effort::Low), price(), false);
        p.session = Some("sess-1".into());
        let mut fx = Effects::default();

        p.input(Input::Turn("hello".into()), &mut fx).unwrap();
        let req = &sent_json(&fx)[0];
        assert_eq!(req["method"], "session/prompt");
        assert_eq!(
            req["params"]["prompt"][0]["text"],
            "Initial context from x100 (background only)\nVOLATILE-INIT\n\nCurrent input\nhello"
        );

        p.line(
            &json!({
                "jsonrpc": "2.0", "method": "session/update",
                "params": { "update": {
                    "sessionUpdate": "tool_call",
                    "toolCallId": "tc1",
                    "name": "write_file",
                    "args": { "path": "a.txt" }
                }}
            })
            .to_string(),
            &mut fx,
        );
        p.line(
            &json!({
                "jsonrpc": "2.0", "method": "session/update",
                "params": { "update": {
                    "sessionUpdate": "tool_call_update",
                    "toolCallId": "tc1",
                    "status": "completed",
                    "content": [{ "type": "content", "content": { "type": "text", "text": "wrote a.txt" } }]
                }}
            })
            .to_string(),
            &mut fx,
        );
        p.line(
            &json!({
                "jsonrpc": "2.0", "method": "session/update",
                "params": { "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": { "type": "text", "text": "Done." }
                }}
            })
            .to_string(),
            &mut fx,
        );
        p.line(
            &json!({
                "jsonrpc": "2.0", "method": "session/update",
                "params": { "update": {
                    "sessionUpdate": "usage_update",
                    "used": 1200,
                    "size": 1048576
                }}
            })
            .to_string(),
            &mut fx,
        );
        p.line(
            &json!({
                "jsonrpc": "2.0", "id": 1,
                "result": {
                    "stopReason": "end_turn",
                    "usage": {
                        "inputTokens": 100,
                        "outputTokens": 7,
                        "cachedReadTokens": 30,
                        "cachedWriteTokens": 0,
                        "thoughtTokens": 3
                    }
                }
            })
            .to_string(),
            &mut fx,
        );

        assert!(matches!(
            &fx.emit[0],
            ConnectionOutput::Placed { output, .. }
                if matches!(**output, ConnectionOutput::ToolCall { ref name, .. } if name == "write_file")
        ));
        assert!(matches!(
            &fx.emit[1],
            ConnectionOutput::Placed { output, .. }
                if matches!(**output, ConnectionOutput::ToolResult { ref output, is_error: false, .. } if output == "wrote a.txt")
        ));
        assert!(matches!(
            &fx.emit[2],
            ConnectionOutput::Placed { streaming: true, output, .. }
                if **output == ConnectionOutput::Text("Done.".into())
        ));
        assert!(matches!(
            &fx.emit[3],
            ConnectionOutput::Placed { streaming: false, output, .. }
                if **output == ConnectionOutput::Text("Done.".into())
        ));
        let expected_usage = Usage {
            input: 100,
            output: 10,
            cache_read: 30,
            cache_write_short: 0,
            cache_write_long: 0,
        };
        assert_eq!(
            fx.emit[4],
            ConnectionOutput::Spent(Spent {
                usage: expected_usage,
                cost: price().cost(&expected_usage),
                basis: CostBasis::Listed,
            })
            .placed(
                None,
                Some(format!(
                    "acp:sess-1:{}:usage:t1",
                    Lease::first(x100_core::id::RunId::from_u128(1))
                ))
            )
        );
        assert_eq!(
            fx.emit[5],
            ConnectionOutput::Context(ContextFill {
                used: 1200,
                window: 1_048_576,
            })
        );
        assert_eq!(fx.emit[6], ConnectionOutput::TurnEnded(TurnEnd::Completed));

        fx.emit.clear();
        fx.send.clear();
        p.input(Input::Turn("again".into()), &mut fx).unwrap();
        assert_eq!(sent_json(&fx)[0]["params"]["prompt"][0]["text"], "again");
        p.line(
            &json!({
                "jsonrpc": "2.0", "method": "session/update",
                "params": { "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": { "type": "text", "text": "\n⚠ agent executor error: Error 401, Status: UNAUTHENTICATED" }
                }}
            })
            .to_string(),
            &mut fx,
        );
        p.line(
            &json!({ "jsonrpc": "2.0", "id": 2, "result": { "stopReason": "end_turn" } })
                .to_string(),
            &mut fx,
        );
        assert!(matches!(
            fx.emit.last(),
            Some(ConnectionOutput::Failed(Failure::Error {
                provider: Some(ProviderFailure::KeyRefused),
                ..
            }))
        ));
    }

    fn turn_of(p: &mut AntigravityAcp, chunks: &[&str]) -> Vec<ConnectionOutput> {
        let mut fx = Effects::default();
        p.input(Input::Turn("go".into()), &mut fx).unwrap();
        let id = sent_json(&fx)[0]["id"].clone();
        for text in chunks {
            p.line(
                &json!({
                    "jsonrpc": "2.0", "method": "session/update",
                    "params": { "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": { "type": "text", "text": text }
                    }}
                })
                .to_string(),
                &mut fx,
            );
        }
        p.line(
            &json!({ "jsonrpc": "2.0", "id": id, "result": { "stopReason": "end_turn" } })
                .to_string(),
            &mut fx,
        );
        fx.emit
    }

    #[test]
    fn a_gemini_input_over_its_window_is_a_prompt_too_long() {
        let said = include_str!("../../fixtures/failures/antigravity-input-token-count.txt");
        assert_eq!(
            failed(said.into()),
            Failure::PromptTooLong {
                detail: said.into()
            }
        );
    }

    #[test]
    fn a_turn_that_is_only_agys_quota_notice_fails_on_a_usage_limit() {
        let recorded = include_str!("../../fixtures/failures/antigravity-third-party-quota.txt");
        for line in recorded.lines() {
            let mut p = AntigravityAcp::new(&test_spec(Effort::Low), price(), false);
            p.session = Some("sess-1".into());
            let said = format!("\n\n{line}\n");
            let out = turn_of(&mut p, &[&said]);
            assert_eq!(
                out.last(),
                Some(&ConnectionOutput::Failed(Failure::Error {
                    detail: line.into(),
                    provider: Some(ProviderFailure::UsageLimit {
                        said: line.into(),
                        resets_at: None,
                        backoff: None,
                    }),
                })),
                "{out:#?}"
            );
            let (a, b) = line.split_at(line.len() / 2);
            let out = turn_of(&mut p, &[a, b]);
            assert!(
                matches!(out.last(), Some(ConnectionOutput::Failed(Failure::Error {
                    provider: Some(ProviderFailure::UsageLimit { said, .. }), ..
                })) if said == line),
                "{out:#?}"
            );
        }
        let mut p = AntigravityAcp::new(&test_spec(Effort::Low), price(), false);
        p.session = Some("sess-1".into());
        let out = turn_of(&mut p, &["The staging quota reached its cap; I raised it."]);
        assert_eq!(
            out.last(),
            Some(&ConnectionOutput::TurnEnded(TurnEnd::Completed))
        );
    }

    #[test]
    fn permission_requests_forward_and_auto_allow_x100_mcp_tools() {
        let mut p = AntigravityAcp::new(&test_spec(Effort::Low), price(), false);
        p.session = Some("sess-1".into());
        let mut fx = Effects::default();

        p.line(
            &json!({
                "jsonrpc": "2.0", "id": 10, "method": "session/request_permission",
                "params": {
                    "toolCall": { "name": "mcp_x100_ping", "args": { "msg": "hi" } },
                    "options": [
                        { "optionId": "allow_once_id", "kind": "allow_once" },
                        { "optionId": "reject_once_id", "kind": "reject_once" }
                    ]
                }
            })
            .to_string(),
            &mut fx,
        );
        assert!(fx.emit.is_empty());
        assert_eq!(
            sent_json(&fx)[0]["result"]["outcome"]["optionId"],
            "allow_once_id"
        );

        fx.send.clear();
        p.line(
            &json!({
                "jsonrpc": "2.0", "id": 11, "method": "session/request_permission",
                "params": {
                    "toolCall": { "name": "run_command", "args": { "command": "ls" } },
                    "options": [
                        { "optionId": "allow_id", "kind": "allow_once" },
                        { "optionId": "deny_id", "kind": "reject_once" }
                    ]
                }
            })
            .to_string(),
            &mut fx,
        );
        let ConnectionOutput::PermissionRequest(req) = &fx.emit[0] else {
            panic!("expected permission request");
        };
        assert_eq!(req.tool, "run_command");
        p.input(
            Input::Answer(
                req.id.clone(),
                Decision::Deny {
                    reason: "no".into(),
                },
            ),
            &mut fx,
        )
        .unwrap();
        assert_eq!(
            sent_json(&fx)[0]["result"]["outcome"]["optionId"],
            "deny_id"
        );
    }

    #[test]
    fn resume_uses_session_resume_and_compaction_emits_compacted() {
        let mut spec = test_spec(Effort::Low);
        spec.resume = Some("prev-sess".into());
        let mut p = AntigravityAcp::new(&spec, price(), false);
        let mut fx = Effects::default();
        p.begin(&mut fx);
        fx.send.clear();
        p.line(
            &json!({
                "jsonrpc": "2.0", "id": 1,
                "result": { "agentInfo": { "version": "1.5.26" } }
            })
            .to_string(),
            &mut fx,
        );
        assert_eq!(sent_json(&fx)[0]["method"], "session/resume");
        assert_eq!(sent_json(&fx)[0]["params"]["sessionId"], "prev-sess");
        assert_eq!(
            sent_json(&fx)[0]["params"]["_meta"]["antigravity"]["eagerMcpServers"],
            json!(["x100"])
        );

        p.session = Some("prev-sess".into());
        fx.send.clear();
        fx.emit.clear();
        p.input(Input::Compact, &mut fx).unwrap();
        assert_eq!(sent_json(&fx)[0]["params"]["prompt"][0]["text"], "/compact");
        let prompt_id = sent_json(&fx)[0]["id"].as_u64().unwrap();
        p.line(
            &json!({ "jsonrpc": "2.0", "id": prompt_id, "result": { "stopReason": "end_turn" } })
                .to_string(),
            &mut fx,
        );
        assert_eq!(fx.emit.last(), Some(&ConnectionOutput::Compacted));
    }
}
