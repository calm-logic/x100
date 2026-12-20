use std::collections::{HashMap, VecDeque};

use serde_json::{Value, json};
use x100_core::ledger::CostBasis;
use x100_core::money::{Money, Usage};
use x100_core::run::Lease;
use x100_core::run::{ContextFill, Failure};
use x100_core::thread::{SubEnd, SubEvent};

use super::rows::{self, Said, blocks};
use super::{TOOLS_SERVER, VERSIONS};
use crate::failure::classify_claude;
use crate::handle::InputError;
use crate::output::{ConnectionOutput, Decision, PermissionId, PermissionRequest, Spent, TurnEnd};
use crate::protocol::{Effects, Input, Protocol, Ready};
use crate::source::Sources;

const INIT: &str = "x100-init";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Turn,
    Compaction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StreamKind {
    Text,
    Thinking,
}

struct ActiveBlock {
    kind: StreamKind,
    source: String,
    buffer: String,
}

pub(crate) struct ClaudeStream {
    system_prompt: String,
    pending_initial: Option<String>,
    expects_tools: bool,
    session: Option<String>,
    phase: Option<Phase>,
    interrupting: bool,
    held_end: Option<ConnectionOutput>,
    context_request: Option<String>,
    model_window: Option<u64>,
    next_request: u64,
    asked: HashMap<String, Value>,
    error_category: Option<String>,
    cost_so_far: f64,
    usage_so_far: Usage,
    mcp_checked: bool,
    turn_seq: u64,
    sources: Sources,
    stream_msg: HashMap<Option<String>, String>,
    stream_blocks: HashMap<(Option<String>, u64), ActiveBlock>,
    streamed_sources: StreamedSources,
}

type StreamedSources = HashMap<(Option<String>, String), VecDeque<(StreamKind, String)>>;

impl ClaudeStream {
    pub(crate) fn new(
        system_prompt: String,
        initial_context: String,
        expects_tools: bool,
        session: Option<String>,
        lease: Lease,
    ) -> Self {
        Self {
            system_prompt,
            pending_initial: (!initial_context.is_empty()).then_some(initial_context),
            expects_tools,
            session,
            phase: None,
            interrupting: false,
            held_end: None,
            context_request: None,
            model_window: None,
            next_request: 0,
            asked: HashMap::new(),
            error_category: None,
            cost_so_far: 0.0,
            usage_so_far: Usage::default(),
            mcp_checked: false,
            turn_seq: 0,
            sources: Sources::new(lease),
            stream_msg: HashMap::new(),
            stream_blocks: HashMap::new(),
            streamed_sources: HashMap::new(),
        }
    }

    pub(crate) fn with_model_window(mut self, window: u64) -> Self {
        self.model_window = Some(window);
        self
    }

    fn request_id(&mut self, what: &str) -> String {
        self.next_request += 1;
        format!("x100-{what}-{}", self.next_request)
    }

    fn user(text: &str) -> Value {
        json!({
            "type": "user",
            "message": { "role": "user", "content": text },
            "parent_tool_use_id": null,
            "session_id": "",
        })
    }

    fn next_event_source(&mut self, message: &Value, tag: &str) -> String {
        let scope = self.scope(message);
        if let Some(uuid) = message["uuid"].as_str().filter(|u| !u.is_empty()) {
            format!("{scope}:{tag}:{uuid}")
        } else {
            self.sources.next(&scope, tag)
        }
    }

    fn on_control_response(&mut self, response: &Value, fx: &mut Effects) {
        let id = response["request_id"].as_str().unwrap_or_default();
        let ok = response["subtype"] == "success";
        let body = &response["response"];
        if id == INIT {
            fx.started = Some(if ok {
                let version = body["claude_code_version"].as_str().unwrap_or("unknown");
                VERSIONS.check(version).map(|warning| Ready {
                    version: version.to_owned(),
                    warnings: warning.into_iter().collect(),
                    session: self.session.clone(),
                })
            } else {
                Err(format!("initialize failed: {}", response["error"]))
            });
            return;
        }
        if self.context_request.as_deref() == Some(id) {
            self.context_request = None;
            let used = body["totalTokens"].as_u64();
            let window = self.model_window.or_else(|| body["maxTokens"].as_u64());
            if let (true, Some(used), Some(window)) = (ok, used, window) {
                fx.emit(ConnectionOutput::Context(ContextFill { used, window }));
            }
            if let Some(end) = self.held_end.take() {
                fx.emit(end);
            }
        }
    }

    fn on_control_request(&mut self, message: &Value, fx: &mut Effects) {
        let id = message["request_id"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let request = &message["request"];
        if request["subtype"] == "can_use_tool" {
            let input = request["input"].clone();
            self.asked.insert(id.clone(), input.clone());
            fx.emit(ConnectionOutput::PermissionRequest(PermissionRequest {
                id: PermissionId(id),
                tool: request["tool_name"].as_str().unwrap_or_default().to_owned(),
                input,
            }));
            return;
        }
        fx.send_json(&json!({
            "type": "control_response",
            "response": {
                "subtype": "error",
                "request_id": id,
                "error": format!("x100 does not handle {}", request["subtype"]),
            },
        }));
    }

    fn scope(&self, message: &Value) -> String {
        let session = self
            .session
            .as_deref()
            .or(message["session_id"].as_str())
            .unwrap_or_default();
        format!("claude:{session}")
    }

    fn take_streamed_source(
        &mut self,
        child: &Option<String>,
        msg_id: Option<&str>,
        kind: StreamKind,
    ) -> Option<String> {
        let msg_id = msg_id?;
        let key = (child.clone(), msg_id.to_owned());
        let queue = self.streamed_sources.get_mut(&key)?;
        let pos = queue.iter().position(|(k, _)| *k == kind)?;
        let (_, source) = queue.remove(pos)?;
        if queue.is_empty() {
            self.streamed_sources.remove(&key);
        }
        Some(source)
    }

    fn on_stream_event(&mut self, message: &Value, fx: &mut Effects) {
        let child = message["parent_tool_use_id"]
            .as_str()
            .filter(|c| !c.is_empty())
            .map(str::to_owned);
        let event = &message["event"];
        let scope = self.scope(message);
        match event["type"].as_str() {
            Some("message_start") => {
                if let Some(id) = event["message"]["id"].as_str().filter(|s| !s.is_empty()) {
                    self.stream_msg.insert(child, id.to_owned());
                }
            }
            Some("content_block_start") => {
                let Some(index) = event["index"].as_u64() else {
                    return;
                };
                let block = &event["content_block"];
                let (kind, initial) = match block["type"].as_str() {
                    Some("text") => (StreamKind::Text, block["text"].as_str().unwrap_or_default()),
                    Some("thinking") => (
                        StreamKind::Thinking,
                        block["thinking"].as_str().unwrap_or_default(),
                    ),
                    _ => return,
                };
                let msg_id = self
                    .stream_msg
                    .get(&child)
                    .cloned()
                    .unwrap_or_else(|| format!("t{}", self.turn_seq));
                let source = format!("{scope}:stream:{msg_id}:{index}");
                if let Some(real_msg_id) = self.stream_msg.get(&child).cloned() {
                    self.streamed_sources
                        .entry((child.clone(), real_msg_id))
                        .or_default()
                        .push_back((kind, source.clone()));
                }
                let active = ActiveBlock {
                    kind,
                    source: source.clone(),
                    buffer: initial.to_owned(),
                };
                if !active.buffer.is_empty() {
                    let out = match kind {
                        StreamKind::Text => ConnectionOutput::Text(active.buffer.clone()),
                        StreamKind::Thinking => ConnectionOutput::Thinking(active.buffer.clone()),
                    };
                    fx.emit(out.placed_streaming(child.clone(), Some(source), true));
                }
                self.stream_blocks.insert((child, index), active);
            }
            Some("content_block_delta") => {
                let Some(index) = event["index"].as_u64() else {
                    return;
                };
                let delta = &event["delta"];
                let Some(active) = self.stream_blocks.get_mut(&(child.clone(), index)) else {
                    return;
                };
                let chunk = match (active.kind, delta["type"].as_str()) {
                    (StreamKind::Text, Some("text_delta")) => delta["text"].as_str(),
                    (StreamKind::Thinking, Some("thinking_delta")) => delta["thinking"].as_str(),
                    _ => None,
                };
                let Some(chunk) = chunk.filter(|c| !c.is_empty()) else {
                    return;
                };
                active.buffer.push_str(chunk);
                let out = match active.kind {
                    StreamKind::Text => ConnectionOutput::Text(active.buffer.clone()),
                    StreamKind::Thinking => ConnectionOutput::Thinking(active.buffer.clone()),
                };
                fx.emit(out.placed_streaming(child, Some(active.source.clone()), true));
            }
            Some("content_block_stop") => {
                let Some(index) = event["index"].as_u64() else {
                    return;
                };
                let Some(active) = self.stream_blocks.remove(&(child.clone(), index)) else {
                    return;
                };
                if !active.buffer.is_empty() {
                    let out = match active.kind {
                        StreamKind::Text => ConnectionOutput::Text(active.buffer),
                        StreamKind::Thinking => ConnectionOutput::Thinking(active.buffer),
                    };
                    fx.emit(out.placed_streaming(child, Some(active.source), false));
                }
            }
            _ => {}
        }
    }

    fn on_assistant(&mut self, message: &Value, fx: &mut Effects) {
        let child = message["parent_tool_use_id"]
            .as_str()
            .filter(|c| !c.is_empty())
            .map(str::to_owned);
        if child.is_none()
            && let Some(category) = message["error"].as_str()
        {
            self.error_category = Some(category.to_owned());
        }
        let msg_id = message["message"]["id"].as_str().filter(|s| !s.is_empty());
        let scope = self.scope(message);
        for block in blocks(message, &scope) {
            let source = match &block.said {
                Said::Text(_) => self
                    .take_streamed_source(&child, msg_id, StreamKind::Text)
                    .or(block.source),
                Said::Thinking(_) => self
                    .take_streamed_source(&child, msg_id, StreamKind::Thinking)
                    .or(block.source),
                _ => block.source,
            };
            match (&child, block.said) {
                (Some(call), said) => fx.emit(rows::output(said, Some(call.clone()), source)),
                (None, Said::Text(text)) => {
                    fx.emit(ConnectionOutput::Text(text).placed(None, source))
                }
                (None, Said::Thinking(text)) => {
                    fx.emit(ConnectionOutput::Thinking(text).placed(None, source))
                }
                (None, said @ Said::Call { .. }) => fx.emit(rows::output(said, None, source)),
                (None, _) => {}
            }
        }
    }

    fn on_user(&mut self, message: &Value, fx: &mut Effects) {
        if let Some(call) = message["parent_tool_use_id"]
            .as_str()
            .filter(|c| !c.is_empty())
        {
            let scope = self.scope(message);
            for block in blocks(message, &scope) {
                fx.emit(rows::output(
                    block.said,
                    Some(call.to_owned()),
                    block.source,
                ));
            }
            return;
        }
        let scope = self.scope(message);
        for block in blocks(message, &scope) {
            match block.said {
                Said::Result { .. } => fx.emit(rows::output(block.said, None, block.source)),
                Said::Input(text) => {
                    fx.emit(ConnectionOutput::InputConfirmed(text).placed(None, block.source))
                }
                _ => {}
            }
        }
    }

    fn on_task(&mut self, message: &Value, fx: &mut Effects) {
        let (Some(call), Some(task)) = (
            message["tool_use_id"].as_str().filter(|c| !c.is_empty()),
            message["task_id"].as_str(),
        ) else {
            return;
        };
        let scope = format!("{}:{task}", self.scope(message));
        let (event, source) = match message["subtype"].as_str() {
            Some("task_started") => (
                SubEvent::Started {
                    kind: message["subagent_type"]
                        .as_str()
                        .or(message["task_type"].as_str())
                        .map(str::to_owned),
                    description: message["description"].as_str().map(str::to_owned),
                    model: None,
                    agent: Some(task.to_owned()),
                },
                format!("{scope}:started"),
            ),
            Some("task_notification") => {
                let summary = message["summary"].as_str().map(str::to_owned);
                let how = match message["status"].as_str() {
                    Some("completed") => SubEnd::Completed { summary },
                    other => SubEnd::Failed {
                        detail: summary.unwrap_or_else(|| other.unwrap_or("ended").to_owned()),
                    },
                };
                (SubEvent::Ended { how }, format!("{scope}:ended"))
            }
            _ => return,
        };
        fx.emit(
            ConnectionOutput::Subagent {
                call: call.to_owned(),
                event,
            }
            .placed(None, Some(source)),
        );
    }

    fn on_compact_boundary(&mut self, message: &Value, fx: &mut Effects) {
        let meta = &message["compact_metadata"];
        let trigger = meta["trigger"].as_str().unwrap_or("auto");
        let detail = match meta["pre_tokens"].as_u64() {
            Some(tokens) => format!("compacted ({trigger}, pre_tokens={tokens})"),
            None => format!("compacted ({trigger})"),
        };
        let source = self.next_event_source(message, "compact");
        fx.emit(ConnectionOutput::CompactionBoundary(detail).placed(None, Some(source)));
    }

    fn on_api_retry(&mut self, message: &Value, fx: &mut Effects) {
        let attempt = message["attempt"].as_u64().unwrap_or(1);
        let max_retries = message["max_retries"].as_u64();
        let error = message["error"]
            .as_str()
            .or_else(|| message["message"].as_str())
            .unwrap_or("retrying request");
        let detail = match max_retries {
            Some(max) => format!("Claude API retry {attempt}/{max}: {error}"),
            None => format!("Claude API retry {attempt}: {error}"),
        };
        let source = self.next_event_source(message, "retry");
        fx.emit(ConnectionOutput::Warning(detail).placed(None, Some(source)));
    }

    fn on_status(&mut self, message: &Value, fx: &mut Effects) {
        let Some(status) = message["status"]
            .as_str()
            .filter(|s| !s.is_empty() && *s != "requesting")
        else {
            return;
        };
        let source = self.next_event_source(message, "status");
        fx.emit(
            ConnectionOutput::Warning(format!("Claude status: {status}"))
                .placed(None, Some(source)),
        );
    }

    fn on_rate_limit(&mut self, message: &Value, fx: &mut Effects) {
        let info = &message["rate_limit_info"];
        let status = info["status"].as_str().unwrap_or("rate_limited");
        let kind = info["rateLimitType"].as_str().unwrap_or("limit");
        let detail = match info["resetsAt"].as_i64() {
            Some(ts) => format!("Claude rate limit ({kind}): {status} (resets_at={ts})"),
            None => format!("Claude rate limit ({kind}): {status}"),
        };
        let source = self.next_event_source(message, "rate_limit");
        fx.emit(ConnectionOutput::Warning(detail).placed(None, Some(source)));
    }

    fn on_init(&mut self, message: &Value, fx: &mut Effects) {
        if !self.expects_tools || self.mcp_checked {
            return;
        }
        self.mcp_checked = true;
        let connected = message["mcp_servers"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|s| s["name"] == TOOLS_SERVER && s["status"] == "connected");
        if !connected {
            let source = self.next_event_source(message, "mcp");
            fx.emit(
                ConnectionOutput::Warning(format!(
                    "Claude Code could not reach the daemon's tools: {}",
                    message["mcp_servers"]
                ))
                .placed(None, Some(source)),
            );
        }
    }

    fn spent(&mut self, result: &Value) -> Spent {
        let total_cost = result["total_cost_usd"]
            .as_f64()
            .unwrap_or(self.cost_so_far);
        let cost = ((total_cost - self.cost_so_far) * 1_000_000.0)
            .round()
            .max(0.0) as u64;
        self.cost_so_far = total_cost;
        let mut total = Usage::default();
        let n = |v: &Value, k: &str| v[k].as_u64().unwrap_or(0);
        for model in result["modelUsage"]
            .as_object()
            .into_iter()
            .flat_map(|m| m.values())
        {
            let long = n(model, "cacheCreationEphemeral1hInputTokens");
            total += Usage {
                input: n(model, "inputTokens"),
                output: n(model, "outputTokens"),
                cache_read: n(model, "cacheReadInputTokens"),
                cache_write_short: n(model, "cacheCreationInputTokens").saturating_sub(long),
                cache_write_long: long,
            };
        }
        let before = self.usage_so_far;
        self.usage_so_far = total;
        Spent {
            usage: Usage {
                input: total.input.saturating_sub(before.input),
                output: total.output.saturating_sub(before.output),
                cache_read: total.cache_read.saturating_sub(before.cache_read),
                cache_write_short: total
                    .cache_write_short
                    .saturating_sub(before.cache_write_short),
                cache_write_long: total
                    .cache_write_long
                    .saturating_sub(before.cache_write_long),
            },
            cost: Money::from_micros(cost),
            basis: CostBasis::Reported,
        }
    }

    fn on_result(&mut self, result: &Value, fx: &mut Effects) {
        self.stream_blocks.clear();
        self.streamed_sources.clear();
        let phase = self.phase.take();
        let interrupted = std::mem::take(&mut self.interrupting);
        let category = self.error_category.take();
        let spent = self.spent(result);
        let spent_source = self.next_event_source(result, "usage");
        let is_error = result["is_error"].as_bool().unwrap_or(false);
        if is_error && !interrupted {
            let detail = result["result"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| result["errors"].to_string());
            let status = result["api_error_status"]
                .as_u64()
                .and_then(|s| u16::try_from(s).ok());
            fx.emit(ConnectionOutput::Spent(spent).placed(None, Some(spent_source)));
            if crate::failure::is_prompt_too_long(&detail) {
                fx.emit(ConnectionOutput::Failed(Failure::PromptTooLong { detail }));
                return;
            }
            let provider = if category.is_some() || result["terminal_reason"] == "api_error" {
                classify_claude(category.as_deref(), status, &detail)
            } else {
                None
            };
            fx.emit(ConnectionOutput::Failed(Failure::Error {
                detail,
                provider,
            }));
            return;
        }
        fx.emit(ConnectionOutput::Spent(spent).placed(None, Some(spent_source)));
        let end = match (phase, interrupted) {
            (Some(Phase::Compaction), _) => ConnectionOutput::Compacted,
            (_, true) => ConnectionOutput::TurnEnded(TurnEnd::Interrupted),
            _ => ConnectionOutput::TurnEnded(TurnEnd::Completed),
        };
        let id = self.request_id("context");
        fx.send_json(&json!({
            "type": "control_request",
            "request_id": id,
            "request": { "subtype": "get_context_usage", "detail": "summary" },
        }));
        self.context_request = Some(id);
        self.held_end = Some(end);
    }
}

impl Protocol for ClaudeStream {
    fn begin(&mut self, fx: &mut Effects) {
        fx.send_json(&json!({
            "type": "control_request",
            "request_id": INIT,
            "request": { "subtype": "initialize", "appendSystemPrompt": self.system_prompt },
        }));
    }

    fn line(&mut self, line: &str, fx: &mut Effects) {
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            fx.emit(ConnectionOutput::Failed(Failure::StreamBroke));
            return;
        };
        match message["type"].as_str() {
            Some("control_response") => self.on_control_response(&message["response"], fx),
            Some("control_request") => self.on_control_request(&message, fx),
            Some("stream_event") => self.on_stream_event(&message, fx),
            Some("assistant") => self.on_assistant(&message, fx),
            Some("user") => self.on_user(&message, fx),
            Some("rate_limit_event") => self.on_rate_limit(&message, fx),
            Some("system") if message["subtype"] == "init" => self.on_init(&message, fx),
            Some("system") if message["subtype"] == "compact_boundary" => {
                self.on_compact_boundary(&message, fx)
            }
            Some("system") if message["subtype"] == "api_retry" => self.on_api_retry(&message, fx),
            Some("system") if message["subtype"] == "status" => self.on_status(&message, fx),
            Some("system")
                if matches!(
                    message["subtype"].as_str(),
                    Some("task_started" | "task_notification")
                ) =>
            {
                self.on_task(&message, fx)
            }
            Some("result") => self.on_result(&message, fx),
            _ => {}
        }
    }

    fn input(&mut self, input: Input, fx: &mut Effects) -> Result<(), InputError> {
        match input {
            Input::Turn(text) => {
                self.phase = Some(Phase::Turn);
                self.turn_seq += 1;
                let text = crate::protocol::turn_text(&mut self.pending_initial, text);
                fx.send_json(&Self::user(&text));
            }
            Input::Compact => {
                self.phase = Some(Phase::Compaction);
                fx.send_json(&Self::user("/compact"));
            }
            Input::Interrupt => {
                self.interrupting = true;
                let id = self.request_id("interrupt");
                fx.send_json(&json!({
                    "type": "control_request",
                    "request_id": id,
                    "request": { "subtype": "interrupt" },
                }));
            }
            Input::Answer(PermissionId(id), decision) => {
                let input = self.asked.remove(&id).unwrap_or(Value::Null);
                let response = match decision {
                    Decision::Allow => json!({ "behavior": "allow", "updatedInput": input }),
                    Decision::Deny { reason } => json!({ "behavior": "deny", "message": reason }),
                };
                fx.send_json(&json!({
                    "type": "control_response",
                    "response": { "subtype": "success", "request_id": id, "response": response },
                }));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_result_refusing_the_prompt_as_too_long_is_its_own_failure() {
        let said = include_str!("../../fixtures/failures/claude-prompt-too-long.txt").trim();
        let mut claude = ClaudeStream::new(
            String::new(),
            String::new(),
            false,
            None,
            Lease::first(x100_core::id::RunId::from_u128(1)),
        );
        let mut fx = Effects::default();
        claude.line(
            &json!({ "type": "result", "is_error": true, "result": said,
                     "terminal_reason": "api_error", "api_error_status": 400 })
            .to_string(),
            &mut fx,
        );
        assert_eq!(
            fx.emit.last(),
            Some(&ConnectionOutput::Failed(Failure::PromptTooLong {
                detail: said.into()
            }))
        );
    }

    #[test]
    fn a_subagents_messages_are_its_own_under_the_call_that_spawned_it() {
        let lines =
            include_str!("../../tests/fixtures/claude-2.1.333-stream-subagents/stream.jsonl");
        let mut claude = ClaudeStream::new(
            String::new(),
            String::new(),
            false,
            Some("s".into()),
            Lease::first(x100_core::id::RunId::from_u128(1)),
        );
        let mut fx = Effects::default();
        for line in lines.lines() {
            claude.line(line, &mut fx);
        }
        let under = |call: &str| -> Vec<&ConnectionOutput> {
            fx.emit
                .iter()
                .filter_map(|o| match o {
                    ConnectionOutput::Placed {
                        parent: Some(p),
                        output,
                        ..
                    } if p == call => Some(&**output),
                    _ => None,
                })
                .collect()
        };
        let a = under("toolu_1_3");
        assert!(
            a.contains(&&ConnectionOutput::Text("child A says ANSWER-A".into())),
            "{a:#?}"
        );
        assert!(
            a.iter()
                .any(|o| matches!(o, ConnectionOutput::ToolCall { name, .. } if name == "Bash"))
        );
        assert!(a.iter().any(|o| matches!(o, ConnectionOutput::ToolResult { output, .. } if output.contains("CHILD-BASH"))));
        let b = under("toolu_1_4");
        assert_eq!(b, [&ConnectionOutput::Text("child B says ANSWER-B".into())]);
        let own_calls: Vec<_> = fx
            .emit
            .iter()
            .filter_map(|o| match o {
                ConnectionOutput::Placed {
                    parent: None,
                    output,
                    ..
                } => match &**output {
                    ConnectionOutput::ToolCall { id, name, .. } => {
                        Some((id.as_str(), name.as_str()))
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect();
        assert_eq!(own_calls, [("toolu_1_3", "Agent"), ("toolu_1_4", "Agent")]);
        let own = |text: &str| {
            fx.emit.iter().any(|o| {
                matches!(o, ConnectionOutput::Placed { parent: None, output, .. }
                if **output == ConnectionOutput::Text(text.into()))
            })
        };
        assert!(own("Both done."));
        assert!(!own("child A says ANSWER-A") && !own("child B says ANSWER-B"));
        let spent = fx
            .emit
            .iter()
            .filter(|o| {
                matches!(
                    o,
                    ConnectionOutput::Placed {
                        source: Some(s),
                        output,
                        ..
                    } if s.contains(":usage:") && matches!(**output, ConnectionOutput::Spent(_))
                )
            })
            .count();
        assert_eq!(spent, 3);
        let lifecycle = |call: &str| -> Vec<SubEvent> {
            fx.emit
                .iter()
                .filter_map(|o| match o {
                    ConnectionOutput::Placed {
                        parent: None,
                        output,
                        ..
                    } => match &**output {
                        ConnectionOutput::Subagent { call: c, event } if c == call => {
                            Some(event.clone())
                        }
                        _ => None,
                    },
                    _ => None,
                })
                .collect()
        };
        let events = lifecycle("toolu_1_3");
        assert!(
            matches!(&events[0], SubEvent::Started { kind: Some(k), description: Some(d), agent: Some(a), .. }
            if k == "general-purpose" && d == "look around" && a == "ab574aa6d38114034"),
            "{events:#?}"
        );
        assert!(
            matches!(&events[1], SubEvent::Ended { how: SubEnd::Completed { summary: Some(s) } } if s == "child A says ANSWER-A")
        );
        assert!(
            fx.emit
                .iter()
                .any(|o| matches!(o, ConnectionOutput::Placed { output, .. }
            if **output == ConnectionOutput::Thinking("PARENT-THOUGHT-SUMMARY".into())))
        );
        let everything = format!("{:?}", fx.emit);
        assert!(!everything.contains("SEALED-DATA") && !everything.contains("signature"));
    }

    #[test]
    fn a_row_told_twice_makes_the_same_call_and_result_under_the_same_ids() {
        let call = json!({ "type": "assistant", "uuid": "u-1", "session_id": "s",
            "parent_tool_use_id": null,
            "message": { "content": [{ "type": "tool_use", "id": "toolu_9", "name": "Bash",
                "input": { "command": "ls" } }] } })
        .to_string();
        let result = json!({ "type": "user", "uuid": "u-2", "session_id": "s",
            "parent_tool_use_id": null,
            "message": { "content": [{ "type": "tool_result", "tool_use_id": "toolu_9",
                "content": "a b" }] } })
        .to_string();
        let mut claude = ClaudeStream::new(
            String::new(),
            String::new(),
            false,
            Some("s".into()),
            Lease::first(x100_core::id::RunId::from_u128(1)),
        );
        let (mut first, mut again) = (Effects::default(), Effects::default());
        for line in [&call, &result] {
            claude.line(line, &mut first);
        }
        for line in [&call, &result] {
            claude.line(line, &mut again);
        }
        assert_eq!(first.emit.len(), 2);
        assert_eq!(first.emit, again.emit);
        for o in &first.emit {
            assert!(
                matches!(o, ConnectionOutput::Placed { source: Some(s), parent: None, .. } if s.starts_with("claude:s:u-")),
                "{o:?}"
            );
        }
    }

    #[test]
    fn stream_deltas_share_source_id_with_final_assistant_row_and_system_events_emit_structured_outputs()
     {
        let mut claude = ClaudeStream::new(
            String::new(),
            String::new(),
            false,
            Some("sess-1".into()),
            Lease::first(x100_core::id::RunId::from_u128(1)),
        );
        let mut fx = Effects::default();
        let events = [
            json!({ "type": "user", "uuid": "u-in", "session_id": "sess-1", "parent_tool_use_id": null,
                "message": { "role": "user", "content": "hello world" } }),
            json!({ "type": "stream_event", "session_id": "sess-1", "parent_tool_use_id": null,
                "event": { "type": "message_start", "message": { "id": "msg_9" } } }),
            json!({ "type": "stream_event", "session_id": "sess-1", "parent_tool_use_id": null,
                "event": { "type": "content_block_start", "index": 0, "content_block": { "type": "thinking", "thinking": "" } } }),
            json!({ "type": "stream_event", "session_id": "sess-1", "parent_tool_use_id": null,
                "event": { "type": "content_block_delta", "index": 0, "delta": { "type": "thinking_delta", "thinking": "Plan " } } }),
            json!({ "type": "stream_event", "session_id": "sess-1", "parent_tool_use_id": null,
                "event": { "type": "content_block_delta", "index": 0, "delta": { "type": "thinking_delta", "thinking": "done." } } }),
            json!({ "type": "stream_event", "session_id": "sess-1", "parent_tool_use_id": null,
                "event": { "type": "content_block_stop", "index": 0 } }),
            json!({ "type": "assistant", "uuid": "u-th", "session_id": "sess-1", "parent_tool_use_id": null,
                "message": { "id": "msg_9", "content": [{ "type": "thinking", "thinking": "Plan done." }] } }),
            json!({ "type": "stream_event", "session_id": "sess-1", "parent_tool_use_id": null,
                "event": { "type": "content_block_start", "index": 1, "content_block": { "type": "text", "text": "" } } }),
            json!({ "type": "stream_event", "session_id": "sess-1", "parent_tool_use_id": null,
                "event": { "type": "content_block_delta", "index": 1, "delta": { "type": "text_delta", "text": "Hi " } } }),
            json!({ "type": "stream_event", "session_id": "sess-1", "parent_tool_use_id": null,
                "event": { "type": "content_block_delta", "index": 1, "delta": { "type": "text_delta", "text": "there" } } }),
            json!({ "type": "stream_event", "session_id": "sess-1", "parent_tool_use_id": null,
                "event": { "type": "content_block_stop", "index": 1 } }),
            json!({ "type": "assistant", "uuid": "u-tx", "session_id": "sess-1", "parent_tool_use_id": null,
                "message": { "id": "msg_9", "content": [{ "type": "text", "text": "Hi there" }] } }),
            json!({ "type": "system", "subtype": "compact_boundary", "uuid": "u-cb", "session_id": "sess-1",
                "compact_metadata": { "trigger": "auto", "pre_tokens": 90000 } }),
            json!({ "type": "system", "subtype": "api_retry", "uuid": "u-rt", "session_id": "sess-1",
                "attempt": 1, "max_retries": 3, "error": "overloaded" }),
            json!({ "type": "rate_limit_event", "uuid": "u-rl", "session_id": "sess-1",
                "rate_limit_info": { "status": "allowed_warning", "rateLimitType": "five_hour", "resetsAt": 1700000000 } }),
        ];
        for e in events {
            claude.line(&e.to_string(), &mut fx);
        }
        assert!(fx.emit.iter().any(|o| matches!(
            o,
            ConnectionOutput::Placed { output, .. } if **output == ConnectionOutput::InputConfirmed("hello world".into())
        )));
        let thinking_sources: Vec<_> = fx
            .emit
            .iter()
            .filter_map(|o| match o {
                ConnectionOutput::Placed {
                    source: Some(s),
                    streaming,
                    output,
                    ..
                } if matches!(**output, ConnectionOutput::Thinking(_)) => {
                    Some((s.clone(), *streaming))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            thinking_sources,
            vec![
                ("claude:sess-1:stream:msg_9:0".into(), true),
                ("claude:sess-1:stream:msg_9:0".into(), true),
                ("claude:sess-1:stream:msg_9:0".into(), false),
                ("claude:sess-1:stream:msg_9:0".into(), false),
            ]
        );
        let text_sources: Vec<_> = fx
            .emit
            .iter()
            .filter_map(|o| match o {
                ConnectionOutput::Placed {
                    source: Some(s),
                    streaming,
                    output,
                    ..
                } if matches!(**output, ConnectionOutput::Text(_)) => Some((s.clone(), *streaming)),
                _ => None,
            })
            .collect();
        assert_eq!(
            text_sources,
            vec![
                ("claude:sess-1:stream:msg_9:1".into(), true),
                ("claude:sess-1:stream:msg_9:1".into(), true),
                ("claude:sess-1:stream:msg_9:1".into(), false),
                ("claude:sess-1:stream:msg_9:1".into(), false),
            ]
        );
        assert!(fx.emit.iter().any(|o| matches!(
            o,
            ConnectionOutput::Placed { source: Some(s), output, .. }
                if s == "claude:sess-1:compact:u-cb"
                && matches!(**output, ConnectionOutput::CompactionBoundary(ref d) if d.contains("90000"))
        )));
        assert!(fx.emit.iter().any(|o| matches!(
            o,
            ConnectionOutput::Placed { source: Some(s), output, .. }
                if s == "claude:sess-1:retry:u-rt"
                && matches!(**output, ConnectionOutput::Warning(ref d) if d.contains("overloaded"))
        )));
        assert!(fx.emit.iter().any(|o| matches!(
            o,
            ConnectionOutput::Placed { source: Some(s), output, .. }
                if s == "claude:sess-1:rate_limit:u-rl"
                && matches!(**output, ConnectionOutput::Warning(ref d) if d.contains("five_hour"))
        )));
    }

    #[test]
    fn assistant_before_content_block_stop_keeps_stream_source_and_requesting_status_is_ignored() {
        let mut claude = ClaudeStream::new(
            String::new(),
            String::new(),
            false,
            Some("sess-2".into()),
            Lease::first(x100_core::id::RunId::from_u128(1)),
        );
        let mut fx = Effects::default();
        let events = [
            json!({ "type": "system", "subtype": "status", "uuid": "u-st1", "session_id": "sess-2",
                "status": "requesting" }),
            json!({ "type": "system", "subtype": "status", "uuid": "u-st2", "session_id": "sess-2",
                "status": "compacting" }),
            json!({ "type": "stream_event", "session_id": "sess-2", "parent_tool_use_id": null,
                "event": { "type": "message_start", "message": { "id": "msg_2" } } }),
            json!({ "type": "stream_event", "session_id": "sess-2", "parent_tool_use_id": null,
                "event": { "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } } }),
            json!({ "type": "stream_event", "session_id": "sess-2", "parent_tool_use_id": null,
                "event": { "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "Edited." } } }),
            json!({ "type": "assistant", "uuid": "u-early", "session_id": "sess-2", "parent_tool_use_id": null,
                "message": { "id": "msg_2", "content": [{ "type": "text", "text": "Edited." }] } }),
            json!({ "type": "stream_event", "session_id": "sess-2", "parent_tool_use_id": null,
                "event": { "type": "content_block_stop", "index": 0 } }),
        ];
        for e in events {
            claude.line(&e.to_string(), &mut fx);
        }
        let warnings: Vec<_> = fx
            .emit
            .iter()
            .filter_map(|o| match o {
                ConnectionOutput::Placed { output, .. } => match &**output {
                    ConnectionOutput::Warning(w) => Some(w.as_str()),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        assert_eq!(warnings, vec!["Claude status: compacting"]);
        let text_sources: Vec<_> = fx
            .emit
            .iter()
            .filter_map(|o| match o {
                ConnectionOutput::Placed {
                    source,
                    streaming,
                    output,
                    ..
                } if **output == ConnectionOutput::Text("Edited.".into()) => {
                    Some((source.as_deref(), *streaming))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            text_sources,
            vec![
                (Some("claude:sess-2:stream:msg_2:0"), true),
                (Some("claude:sess-2:stream:msg_2:0"), false),
                (Some("claude:sess-2:stream:msg_2:0"), false),
            ]
        );
    }
}
