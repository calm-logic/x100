//! The `agy acp` protocol (Agent Client Protocol, JSON-RPC 2.0 on stdio), as verified against
//! Antigravity 1.5.14 on the fake provider.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};
use x100_core::driver::{ContextFill, Failure};
use x100_core::effort::Effort;
use x100_core::ledger::CostBasis;
use x100_core::money::{Price, Usage};

use super::VERSIONS;
use crate::failure::{classify_antigravity, is_prompt_too_long, login_not_saved};
use crate::handle::InputError;
use crate::harness::{DriverSpec, ToolEndpoint};
use crate::limits::quota_notice;
use crate::output::{Decision, DriverOutput, PermissionId, PermissionRequest, Spent, TurnEnd};
use crate::protocol::{Effects, Input, Protocol, Ready};

/// A failed prompt, in the words of a login that could not be saved when that is what it is.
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

/// The MCP server name x100's tools appear under.
const TOOLS_SERVER: &str = "x100";

/// Prefix `agy` writes in an `agent_message_chunk` when the underlying model call fails.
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
    start_pack: String,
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
    last_context: Option<ContextFill>,
    turn_error: Option<String>,
    /// What the agent said this turn, which is `agy`'s own notice when a quota is spent.
    turn_text: String,
    /// The thought `agy` has streamed since its last update of another kind, which is one entry
    /// of the transcript. ACP's `agent_thought_chunk` is what the agent shows its user of its
    /// reasoning, so it is kept as thinking; the model's hidden reasoning is never in it.
    thought: String,
    seen_tools: HashSet<String>,
    emitted_results: HashSet<String>,
    approvals: HashMap<String, PendingApproval>,
}

impl AntigravityAcp {
    pub(crate) fn new(spec: &DriverSpec, price: Price, api_key_auth: bool) -> Self {
        Self {
            start_pack: spec.start_pack.clone(),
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
            last_context: None,
            turn_error: None,
            turn_text: String::new(),
            thought: String::new(),
            seen_tools: HashSet::new(),
            emitted_results: HashSet::new(),
            approvals: HashMap::new(),
        }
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

    fn open_session(&mut self, fx: &mut Effects) {
        let mcp = self.mcp_servers();
        if let Some(session_id) = self.resume.clone() {
            let params = json!({
                "sessionId": session_id,
                "cwd": self.cwd,
                "mcpServers": mcp,
            });
            self.request(Request::SessionResume, "session/resume", params, fx);
        } else {
            let mut params = json!({
                "cwd": self.cwd,
                "mcpServers": mcp,
            });
            if !self.start_pack.is_empty() {
                params["_meta"] = json!({
                    "antigravity": {
                        "systemPrompt": {
                            "append": self.start_pack,
                        }
                    }
                });
            }
            self.request(Request::SessionNew, "session/new", params, fx);
        }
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
                // Some models do not expose configurable thought levels; continue with a warning.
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
                self.phase = None;
                self.turn_error = None;
                let detail = error["message"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| error.to_string());
                fx.emit(DriverOutput::Failed(failed(detail)));
            }
            (Request::Prompt, None) => self.on_prompt_completed(result, fx),
            (Request::Other, Some(error)) => {
                fx.emit(DriverOutput::Warning(format!(
                    "Antigravity answered with an error: {error}"
                )));
            }
            (Request::Other, None) => {}
        }
    }

    /// Emits the thought streamed so far as one piece of thinking.
    fn flush_thought(&mut self, fx: &mut Effects) {
        let thought = std::mem::take(&mut self.thought);
        if !thought.trim().is_empty() {
            fx.emit(DriverOutput::Thinking(thought));
        }
    }

    fn on_prompt_completed(&mut self, result: &Value, fx: &mut Effects) {
        self.flush_thought(fx);
        let phase = self.phase.take();
        let usage = extract_usage(&result["usage"]);
        let cost = self.price.cost(&usage);
        fx.emit(DriverOutput::Spent(Spent {
            usage,
            cost,
            basis: CostBasis::Listed,
        }));
        if let Some(detail) = self.turn_error.take() {
            fx.emit(DriverOutput::Failed(failed(detail)));
            return;
        }
        // A spent quota comes as the turn's ordinary text, and the turn then ends as completed:
        // it is the account's failure, not the agent's answer. The reset is read from the words.
        let said = std::mem::take(&mut self.turn_text);
        if quota_notice(&said) {
            let said = said.trim().to_owned();
            fx.emit(DriverOutput::Failed(Failure::Error {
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
            Some("cancelled") => fx.emit(DriverOutput::TurnEnded(TurnEnd::Interrupted)),
            _ if phase == Some(Phase::Compaction) => {
                if let Some(ctx) = self.last_context.take() {
                    fx.emit(DriverOutput::Context(ctx));
                }
                fx.emit(DriverOutput::Compacted);
            }
            _ => {
                if let Some(ctx) = self.last_context.take() {
                    fx.emit(DriverOutput::Context(ctx));
                }
                fx.emit(DriverOutput::TurnEnded(TurnEnd::Completed));
            }
        }
    }

    fn on_notification(&mut self, message: &Value, fx: &mut Effects) {
        if message["method"].as_str() != Some("session/update") {
            return;
        }
        let update = &message["params"]["update"];
        let kind = update["sessionUpdate"].as_str();
        if kind != Some("agent_thought_chunk") {
            self.flush_thought(fx);
        }
        match kind {
            Some(kind @ ("agent_message_chunk" | "agent_thought_chunk")) => {
                let content = &update["content"];
                if content["type"].as_str() == Some("text")
                    && let Some(text) = content["text"].as_str()
                {
                    if text.contains(EXECUTOR_ERROR_MARKER) {
                        self.turn_error = Some(text.trim().to_owned());
                    } else if !text.is_empty() {
                        if kind == "agent_message_chunk" {
                            self.turn_text.push_str(text);
                            fx.emit(DriverOutput::Text(text.to_owned()));
                        } else {
                            self.thought.push_str(text);
                        }
                    }
                }
            }
            Some("tool_call") => {
                let id = update["toolCallId"].as_str().unwrap_or_default().to_owned();
                if !id.is_empty() && !self.seen_tools.insert(id.clone()) {
                    return;
                }
                let name = tool_name(update);
                let input = tool_input(update);
                fx.emit(DriverOutput::ToolCall { id, name, input });
                // A tool that finished before agy told of it comes as one `tool_call` already
                // completed, with its result and no update after (seen on a busy machine).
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
            _ => {}
        }
    }

    /// The result of a tool call whose `update` says it completed or failed, once per call.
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
        fx.emit(DriverOutput::ToolResult {
            id,
            output,
            is_error: status == Some("failed"),
        });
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

        // The daemon gates its own MCP tools, so never block them on a harness permission prompt.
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
        fx.emit(DriverOutput::PermissionRequest(PermissionRequest {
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
            fx.emit(DriverOutput::Failed(Failure::StreamBroke));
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
                self.turn_error = None;
                self.turn_text.clear();
                self.seen_tools.clear();
                self.emitted_results.clear();
                let text = match self.pending_initial.take() {
                    Some(init) => format!("{init}\n\n---\n\n{text}"),
                    None => text,
                };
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
                self.turn_error = None;
                self.turn_text.clear();
                self.seen_tools.clear();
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
    // `agy` already subtracts cached reads from `inputTokens`. Thought tokens are billed as output.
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
    use x100_core::id::DriverId;

    fn test_spec(effort: Effort) -> DriverSpec {
        DriverSpec {
            driver: DriverId::from_u128(1),
            model: ModelName("gemini-3.8-flash".into()),
            effort,
            dir: "/work".into(),
            state: "/state".into(),
            wrap: CommandWrapper::identity(),
            expose: crate::Expose::nothing(),
            tmp: None,
            start_pack: "STATIC-START-PACK".into(),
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
                "result": { "protocolVersion": 1, "agentInfo": { "name": "antigravity", "version": "1.5.14" } }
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
        assert_eq!(ready.version, "1.5.14");
        assert_eq!(ready.session.as_deref(), Some("sess-1"));
    }

    /// agy tells of a tool that finished before it reported the call in one `tool_call`, already
    /// completed and with no update after: its result is still the turn's, once.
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
                .filter(|o| matches!(o, DriverOutput::ToolResult { id, is_error: false, .. } if id == "call_1"))
                .count()
        };
        assert_eq!(results(&fx), 1, "{:?}", fx.emit);
        // An update that comes after all the same is not a second result.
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
            matches!(&fx.emit[0], DriverOutput::ToolCall { id, name, .. } if id == "call_1" && name == "write_file"),
            "{:?}",
            fx.emit
        );
        assert_eq!(results(&fx), 1, "{:?}", fx.emit);
    }

    /// `agent_thought_chunk` is what `agy` shows its user of its reasoning, streamed in pieces:
    /// it is kept as one piece of thinking, apart from what the agent said.
    #[test]
    fn thought_chunks_are_one_piece_of_thinking_and_not_the_agents_words() {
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
        assert!(
            fx.emit.is_empty(),
            "held until the thought is over: {:?}",
            fx.emit
        );
        p.line(&update("agent_message_chunk", "Done."), &mut fx);
        p.line(
            &json!({ "jsonrpc": "2.0", "id": 1, "result": { "stopReason": "end_turn",
                "usage": { "inputTokens": 1, "outputTokens": 1 } } })
            .to_string(),
            &mut fx,
        );
        assert_eq!(
            fx.emit[0],
            DriverOutput::Thinking("Check the schema first.".into())
        );
        assert_eq!(fx.emit[1], DriverOutput::Text("Done.".into()));
    }

    #[test]
    fn turn_streams_text_tools_usage_context_and_executor_errors() {
        let mut p = AntigravityAcp::new(&test_spec(Effort::Low), price(), false);
        p.session = Some("sess-1".into());
        let mut fx = Effects::default();

        // First turn prepends initial_context once.
        p.input(Input::Turn("hello".into()), &mut fx).unwrap();
        let req = &sent_json(&fx)[0];
        assert_eq!(req["method"], "session/prompt");
        assert_eq!(
            req["params"]["prompt"][0]["text"],
            "VOLATILE-INIT\n\n---\n\nhello"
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

        assert!(matches!(&fx.emit[0], DriverOutput::ToolCall { name, .. } if name == "write_file"));
        assert!(matches!(
            &fx.emit[1],
            DriverOutput::ToolResult { output, is_error: false, .. } if output == "wrote a.txt"
        ));
        assert_eq!(fx.emit[2], DriverOutput::Text("Done.".into()));
        let expected_usage = Usage {
            input: 100,
            output: 10,
            cache_read: 30,
            cache_write_short: 0,
            cache_write_long: 0,
        };
        assert_eq!(
            fx.emit[3],
            DriverOutput::Spent(Spent {
                usage: expected_usage,
                cost: price().cost(&expected_usage),
                basis: CostBasis::Listed,
            })
        );
        assert_eq!(
            fx.emit[4],
            DriverOutput::Context(ContextFill {
                used: 1200,
                window: 1_048_576,
            })
        );
        assert_eq!(fx.emit[5], DriverOutput::TurnEnded(TurnEnd::Completed));

        // Second turn does not repeat initial_context, and executor error chunk becomes Failed.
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
            Some(DriverOutput::Failed(Failure::Error {
                provider: Some(ProviderFailure::KeyRefused),
                ..
            }))
        ));
    }

    /// One turn of `text` chunks, ended as `agy` ended the turns the quota stopped: completed.
    fn turn_of(p: &mut AntigravityAcp, chunks: &[&str]) -> Vec<DriverOutput> {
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

    /// PRD-84: `agy`'s notice of a spent third-party quota, as recorded, arrives as the turn's
    /// text in a turn that ends as completed. It is a usage limit, not the agent's answer.
    #[test]
    fn a_turn_that_is_only_agys_quota_notice_fails_on_a_usage_limit() {
        let recorded = include_str!("../../fixtures/failures/antigravity-third-party-quota.txt");
        for line in recorded.lines() {
            let mut p = AntigravityAcp::new(&test_spec(Effort::Low), price(), false);
            p.session = Some("sess-1".into());
            // As the transcript showed it: blank lines, then the notice.
            let said = format!("\n\n{line}\n");
            let out = turn_of(&mut p, &[&said]);
            assert_eq!(
                out.last(),
                Some(&DriverOutput::Failed(Failure::Error {
                    detail: line.into(),
                    provider: Some(ProviderFailure::UsageLimit {
                        said: line.into(),
                        resets_at: None,
                        backoff: None,
                    }),
                })),
                "{out:#?}"
            );
            // Split across chunks it is the same notice.
            let (a, b) = line.split_at(line.len() / 2);
            let out = turn_of(&mut p, &[a, b]);
            assert!(
                matches!(out.last(), Some(DriverOutput::Failed(Failure::Error {
                    provider: Some(ProviderFailure::UsageLimit { said, .. }), ..
                })) if said == line),
                "{out:#?}"
            );
        }
        // An answer that mentions a quota, and the turn after a notice, end as completed.
        let mut p = AntigravityAcp::new(&test_spec(Effort::Low), price(), false);
        p.session = Some("sess-1".into());
        let out = turn_of(&mut p, &["The staging quota reached its cap; I raised it."]);
        assert_eq!(
            out.last(),
            Some(&DriverOutput::TurnEnded(TurnEnd::Completed))
        );
    }

    #[test]
    fn permission_requests_forward_and_auto_allow_x100_mcp_tools() {
        let mut p = AntigravityAcp::new(&test_spec(Effort::Low), price(), false);
        p.session = Some("sess-1".into());
        let mut fx = Effects::default();

        // x100 MCP tools are auto-approved without prompting the daemon.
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

        // Other tools go to the daemon.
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
        let DriverOutput::PermissionRequest(req) = &fx.emit[0] else {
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
                "result": { "agentInfo": { "version": "1.5.14" } }
            })
            .to_string(),
            &mut fx,
        );
        assert_eq!(sent_json(&fx)[0]["method"], "session/resume");
        assert_eq!(sent_json(&fx)[0]["params"]["sessionId"], "prev-sess");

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
        assert_eq!(fx.emit.last(), Some(&DriverOutput::Compacted));
    }
}
