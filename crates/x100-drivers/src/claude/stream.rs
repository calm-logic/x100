//! Claude Code's stream-json protocol: `SDKMessage` lines out, user messages and control requests
//! in. The shapes are those of the Agent SDK's `sdk.d.ts` at 2.1.322, as seen against the fake
//! provider.
//!
//! A subagent's messages come in the same stream, each marked with `parent_tool_use_id`, the id of
//! the tool call that spawned it. Such a message is the subagent's own work: it is passed on with
//! that call as its parent, and never counts as the driver's text, its failure or its turn. The
//! `task_started` and `task_notification` system messages say when a subagent began and how it
//! ended. A turn's `result` already totals the subagents' usage, so none is read from their
//! messages. Only the model's `thinking` text is read as thinking: `redacted_thinking`, whose
//! content is encrypted, and a thinking block's signature are never kept.

use std::collections::HashMap;

use serde_json::{Value, json};
use x100_core::driver::{ContextFill, Failure};
use x100_core::ledger::CostBasis;
use x100_core::money::{Money, Usage};
use x100_core::transcript::{SubEnd, SubEvent};

use super::rows::{self, Said, blocks};
use super::{TOOLS_SERVER, VERSIONS};
use crate::failure::classify_claude;
use crate::handle::InputError;
use crate::output::{Decision, DriverOutput, PermissionId, PermissionRequest, Spent, TurnEnd};
use crate::protocol::{Effects, Input, Protocol, Ready};

const INIT: &str = "x100-init";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Turn,
    Compaction,
}

pub(crate) struct ClaudeStream {
    start_pack: String,
    pending_initial: Option<String>,
    expects_tools: bool,
    session: Option<String>,
    phase: Option<Phase>,
    interrupting: bool,
    /// The end of a turn or compaction, held back until the context fill it asked for arrives.
    held_end: Option<DriverOutput>,
    context_request: Option<String>,
    next_request: u64,
    /// Each pending permission request's tool input, which an `allow` must send back.
    asked: HashMap<String, Value>,
    /// The error category of the turn's last assistant message, for classifying its failure.
    error_category: Option<String>,
    /// Running totals from the last `result`: Claude Code reports cost and usage since it started.
    cost_so_far: f64,
    usage_so_far: Usage,
    mcp_checked: bool,
}

impl ClaudeStream {
    pub(crate) fn new(
        start_pack: String,
        initial_context: String,
        expects_tools: bool,
        session: Option<String>,
    ) -> Self {
        Self {
            start_pack,
            pending_initial: (!initial_context.is_empty()).then_some(initial_context),
            expects_tools,
            session,
            phase: None,
            interrupting: false,
            held_end: None,
            context_request: None,
            next_request: 0,
            asked: HashMap::new(),
            error_category: None,
            cost_so_far: 0.0,
            usage_so_far: Usage::default(),
            mcp_checked: false,
        }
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
            let window = body["maxTokens"].as_u64();
            if let (true, Some(used), Some(window)) = (ok, used, window) {
                fx.emit(DriverOutput::Context(ContextFill { used, window }));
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
            fx.emit(DriverOutput::PermissionRequest(PermissionRequest {
                id: PermissionId(id),
                tool: request["tool_name"].as_str().unwrap_or_default().to_owned(),
                input,
            }));
            return;
        }
        // Hooks, elicitation and dialogs are not used; answering keeps the turn from waiting.
        fx.send_json(&json!({
            "type": "control_response",
            "response": {
                "subtype": "error",
                "request_id": id,
                "error": format!("x100 does not handle {}", request["subtype"]),
            },
        }));
    }

    /// The session's id as blocks are scoped to it: the one x100 named, else the one the message
    /// says.
    fn scope(&self, message: &Value) -> String {
        let session = self
            .session
            .as_deref()
            .or(message["session_id"].as_str())
            .unwrap_or_default();
        format!("claude:{session}")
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
        let scope = self.scope(message);
        for block in blocks(message, &scope) {
            match (&child, block.said) {
                (Some(call), said) => fx.emit(rows::output(said, Some(call.clone()), block.source)),
                (None, Said::Text(text)) => {
                    fx.emit(DriverOutput::Text(text).placed(None, block.source))
                }
                (None, Said::Thinking(text)) => {
                    fx.emit(DriverOutput::Thinking(text).placed(None, block.source))
                }
                // With the id of its row, so that the same row told again is one call.
                (None, said @ Said::Call { .. }) => fx.emit(rows::output(said, None, block.source)),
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
        // The driver's own results, each with the id of its row.
        let scope = self.scope(message);
        for block in blocks(message, &scope) {
            if matches!(block.said, Said::Result { .. }) {
                fx.emit(rows::output(block.said, None, block.source));
            }
        }
    }

    /// A subagent began, or ended. Its id here is the one its messages are marked with.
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
            DriverOutput::Subagent {
                call: call.to_owned(),
                event,
            }
            .placed(None, Some(source)),
        );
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
            fx.emit(DriverOutput::Warning(format!(
                "Claude Code could not reach the daemon's tools: {}",
                message["mcp_servers"]
            )));
        }
    }

    /// Cost and tokens since the last `result`, from the running totals Claude Code reports.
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
        let phase = self.phase.take();
        let interrupted = std::mem::take(&mut self.interrupting);
        let category = self.error_category.take();
        let spent = self.spent(result);
        let is_error = result["is_error"].as_bool().unwrap_or(false);
        if is_error && !interrupted {
            let detail = result["result"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| result["errors"].to_string());
            let status = result["api_error_status"]
                .as_u64()
                .and_then(|s| u16::try_from(s).ok());
            fx.emit(DriverOutput::Spent(spent));
            if crate::failure::is_prompt_too_long(&detail) {
                fx.emit(DriverOutput::Failed(Failure::PromptTooLong { detail }));
                return;
            }
            let provider = if category.is_some() || result["terminal_reason"] == "api_error" {
                classify_claude(category.as_deref(), status, &detail)
            } else {
                None
            };
            fx.emit(DriverOutput::Failed(Failure::Error { detail, provider }));
            return;
        }
        fx.emit(DriverOutput::Spent(spent));
        let end = match (phase, interrupted) {
            (Some(Phase::Compaction), _) => DriverOutput::Compacted,
            (_, true) => DriverOutput::TurnEnded(TurnEnd::Interrupted),
            _ => DriverOutput::TurnEnded(TurnEnd::Completed),
        };
        // Ask how full the context is now, and end the turn when the answer arrives.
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
            "request": { "subtype": "initialize", "appendSystemPrompt": self.start_pack },
        }));
    }

    fn line(&mut self, line: &str, fx: &mut Effects) {
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            fx.emit(DriverOutput::Failed(Failure::StreamBroke));
            return;
        };
        match message["type"].as_str() {
            Some("control_response") => self.on_control_response(&message["response"], fx),
            Some("control_request") => self.on_control_request(&message, fx),
            Some("assistant") => self.on_assistant(&message, fx),
            Some("user") => self.on_user(&message, fx),
            Some("system") if message["subtype"] == "init" => self.on_init(&message, fx),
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
                let text = match self.pending_initial.take() {
                    Some(init) => format!("{init}\n\n---\n\n{text}"),
                    None => text,
                };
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
        let mut claude = ClaudeStream::new(String::new(), String::new(), false, None);
        let mut fx = Effects::default();
        claude.line(
            &json!({ "type": "result", "is_error": true, "result": said,
                     "terminal_reason": "api_error", "api_error_status": 400 })
            .to_string(),
            &mut fx,
        );
        assert_eq!(
            fx.emit.last(),
            Some(&DriverOutput::Failed(Failure::PromptTooLong {
                detail: said.into()
            }))
        );
    }

    /// What the real program's stream held for two subagents given one description: each
    /// subagent's messages say which call spawned it, and none of them is the driver's.
    #[test]
    fn a_subagents_messages_are_its_own_under_the_call_that_spawned_it() {
        let lines =
            include_str!("../../tests/fixtures/claude-2.1.333-stream-subagents/stream.jsonl");
        let mut claude = ClaudeStream::new(String::new(), String::new(), false, Some("s".into()));
        let mut fx = Effects::default();
        for line in lines.lines() {
            claude.line(line, &mut fx);
        }
        let under = |call: &str| -> Vec<&DriverOutput> {
            fx.emit
                .iter()
                .filter_map(|o| match o {
                    DriverOutput::Placed {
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
            a.contains(&&DriverOutput::Text("child A says ANSWER-A".into())),
            "{a:#?}"
        );
        assert!(
            a.iter()
                .any(|o| matches!(o, DriverOutput::ToolCall { name, .. } if name == "Bash"))
        );
        assert!(a.iter().any(|o| matches!(o, DriverOutput::ToolResult { output, .. } if output.contains("CHILD-BASH"))));
        let b = under("toolu_1_4");
        assert_eq!(b, [&DriverOutput::Text("child B says ANSWER-B".into())]);
        // The driver's own calls are the two spawns, and its words are its own.
        let own_calls: Vec<_> = fx
            .emit
            .iter()
            .filter_map(|o| match o {
                DriverOutput::Placed {
                    parent: None,
                    output,
                    ..
                } => match &**output {
                    DriverOutput::ToolCall { id, name, .. } => Some((id.as_str(), name.as_str())),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        assert_eq!(own_calls, [("toolu_1_3", "Agent"), ("toolu_1_4", "Agent")]);
        let own = |text: &str| {
            fx.emit.iter().any(|o| {
                matches!(o, DriverOutput::Placed { parent: None, output, .. }
                if **output == DriverOutput::Text(text.into()))
            })
        };
        assert!(own("Both done."));
        assert!(!own("child A says ANSWER-A") && !own("child B says ANSWER-B"));
        // The program's usage is what its `result`s total: three of them, and none from a subagent.
        let spent = fx
            .emit
            .iter()
            .filter(|o| matches!(o, DriverOutput::Spent(_)))
            .count();
        assert_eq!(spent, 3);
        // A subagent's start and end are the driver's thread's, joined by the call.
        let lifecycle = |call: &str| -> Vec<SubEvent> {
            fx.emit
                .iter()
                .filter_map(|o| match o {
                    DriverOutput::Placed {
                        parent: None,
                        output,
                        ..
                    } => match &**output {
                        DriverOutput::Subagent { call: c, event } if c == call => {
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
        // The thinking the model shows is kept as thinking, and what it sealed is nowhere.
        assert!(
            fx.emit
                .iter()
                .any(|o| matches!(o, DriverOutput::Placed { output, .. }
            if **output == DriverOutput::Thinking("PARENT-THOUGHT-SUMMARY".into())))
        );
        let everything = format!("{:?}", fx.emit);
        assert!(!everything.contains("SEALED-DATA") && !everything.contains("signature"));
    }

    /// The same assistant row, delivered twice, is the same call: both tellings carry the row's
    /// id, so the call is recorded once and opens one call to wait for.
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
        let mut claude = ClaudeStream::new(String::new(), String::new(), false, Some("s".into()));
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
                matches!(o, DriverOutput::Placed { source: Some(s), parent: None, .. } if s.starts_with("claude:s:u-")),
                "{o:?}"
            );
        }
    }
}
