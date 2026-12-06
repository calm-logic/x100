//! A fake model provider on localhost, so the real harnesses can be driven end to end at no cost.
//!
//! It speaks enough of the Anthropic Messages API (`POST /v1/messages`, streaming), the OpenAI
//! Responses API (`POST /v1/responses`, streaming), and the Google Gemini API
//! (`POST /v1beta/models/*:streamGenerateContent`, streaming) to play a queue of [`Reply`] values,
//! one per model request, and records every request. It also serves a minimal MCP endpoint at
//! `/mcp` with one tool, `ping`, standing in for the daemon's tools, and refuses and records any
//! `CONNECT`, so a harness pointed at it as its proxy cannot reach anything else.
//!
//! One provider can play several agents at once: [`FakeProvider::reply_for`] queues replies for
//! the requests whose system prompt holds a marker, such as a worker's charter. And since ids are
//! made while the run goes, a string `{{last:PREFIX}}` in a tool's input becomes the id that follows
//! the last `PREFIX` in the request, as a model reads an id from its input or a tool's result.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{JoinHandle, JoinSet};

use crate::http;

/// Tokens every reply reports: fresh input, cache reads and writes, and output.
pub const REPLY_INPUT: u64 = 100;
pub const REPLY_CACHE_READ: u64 = 30;
/// Anthropic replies only: OpenAI's usage has no cache writes.
pub const REPLY_CACHE_WRITE: u64 = 20;
pub const REPLY_OUTPUT: u64 = 7;

/// What the provider answers to the next model request.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    Text(String),
    /// An Anthropic `tool_use`, or an OpenAI `function_call` whose arguments are `input`.
    Tool {
        name: String,
        input: Value,
    },
    /// An OpenAI custom tool call with free-form input, such as Codex's `apply_patch`.
    Freeform {
        name: String,
        input: String,
    },
    /// An HTTP error with the provider's error body.
    Status(u16),
    /// An OpenAI `compaction` item, which Codex asks for when it compacts on an OpenAI login.
    /// Its content is opaque to Codex and goes back in the next request.
    Compaction(String),
    /// One Anthropic message of several content blocks, such as a thought, some text and two
    /// parallel tool calls. Anthropic only: the other providers' replies are one item.
    Blocks(Vec<Block>),
    /// The reply, sent only after this many milliseconds, so one of several concurrent requests,
    /// such as a subagent's, comes late.
    After(u64, Box<Reply>),
}

/// A content block of an Anthropic message, for [`Reply::Blocks`].
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Text(String),
    /// A thinking block with the text the model shows.
    Thinking(String),
    /// A thinking block whose content is encrypted: what a model hides from the user.
    RedactedThinking(String),
    Tool {
        name: String,
        input: Value,
    },
}

/// A model request the provider received.
#[derive(Debug, Clone)]
pub struct Recorded {
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Value,
}

impl Recorded {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// A JSON-RPC message the MCP endpoint received.
#[derive(Debug, Clone)]
pub struct McpCall {
    pub method: String,
    pub authorization: Option<String>,
    pub params: Value,
}

#[derive(Default)]
struct Shared {
    replies: VecDeque<Reply>,
    /// Queues for the requests whose system prompt holds the marker, tried before `replies`.
    routed: Vec<(String, VecDeque<Reply>)>,
    /// Queues for the requests whose first message holds the marker, tried before `routed`: how a
    /// subagent, whose own prompt is that message, is told from its parent and its sibling.
    asked: Vec<(String, VecDeque<Reply>)>,
    requests: Vec<Recorded>,
    mcp: Vec<McpCall>,
    connects: Vec<String>,
    next_id: u64,
}

pub struct FakeProvider {
    addr: SocketAddr,
    shared: Arc<Mutex<Shared>>,
    server: JoinHandle<()>,
}

impl Drop for FakeProvider {
    fn drop(&mut self) {
        // Aborting the server drops its connections, including any held open.
        self.server.abort();
    }
}

impl FakeProvider {
    pub async fn start() -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let shared = Arc::new(Mutex::new(Shared::default()));
        let state = Arc::clone(&shared);
        let server = tokio::spawn(async move {
            let mut connections = JoinSet::new();
            while let Ok((stream, _)) = listener.accept().await {
                connections.spawn(serve(stream, Arc::clone(&state)));
                while connections.try_join_next().is_some() {}
            }
        });
        Ok(Self {
            addr,
            shared,
            server,
        })
    }

    /// The base URL, `http://127.0.0.1:<port>`.
    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn mcp_url(&self) -> String {
        format!("{}/mcp", self.url())
    }

    /// Queues the answer to a later model request, in order.
    pub fn reply(&self, reply: Reply) {
        self.shared.lock().expect("lock").replies.push_back(reply);
    }

    /// Queues the answer to a later model request whose system prompt holds `marker`, in order.
    /// Such a request takes only from this queue.
    pub fn reply_for(&self, marker: &str, reply: Reply) {
        let mut shared = self.shared.lock().expect("lock");
        match shared.routed.iter_mut().find(|(m, _)| m == marker) {
            Some((_, queue)) => queue.push_back(reply),
            None => shared
                .routed
                .push((marker.to_owned(), VecDeque::from([reply]))),
        }
    }

    /// Queues the answer to a later model request whose first message holds `marker`, in order.
    /// A subagent's conversation starts with the prompt its parent gave it, so this tells a child
    /// from its parent and from its sibling.
    pub fn reply_to_first(&self, marker: &str, reply: Reply) {
        let mut shared = self.shared.lock().expect("lock");
        match shared.asked.iter_mut().find(|(m, _)| m == marker) {
            Some((_, queue)) => queue.push_back(reply),
            None => shared
                .asked
                .push((marker.to_owned(), VecDeque::from([reply]))),
        }
    }

    /// Replies queued and not yet used, routed ones included.
    pub fn unused(&self) -> usize {
        let shared = self.shared.lock().expect("lock");
        shared.replies.len()
            + shared.routed.iter().map(|(_, q)| q.len()).sum::<usize>()
            + shared.asked.iter().map(|(_, q)| q.len()).sum::<usize>()
    }

    pub fn requests(&self) -> Vec<Recorded> {
        self.shared.lock().expect("lock").requests.clone()
    }

    pub fn mcp_calls(&self) -> Vec<McpCall> {
        self.shared.lock().expect("lock").mcp.clone()
    }

    /// Every host a client tried to reach through this server as its proxy.
    pub fn proxy_attempts(&self) -> Vec<String> {
        self.shared.lock().expect("lock").connects.clone()
    }
}

async fn serve(mut stream: TcpStream, shared: Arc<Mutex<Shared>>) {
    let Ok(request) = http::read_request(&mut stream).await else {
        return;
    };
    let (status, content_type, body, late) = answer(&request, &shared);
    // `hold` answers only after the seconds it is given, without the lock, so a harness's own
    // limit on how long a tool call may stay open can be measured.
    if let Some(secs) = held(&request) {
        tokio::time::sleep(std::time::Duration::from_secs(secs)).await;
    }
    if late > 0 {
        tokio::time::sleep(std::time::Duration::from_millis(late)).await;
    }
    let _ = http::respond(&mut stream, status, content_type, &body).await;
}

/// The seconds a `tools/call` of `hold` asks to be held for.
fn held(request: &http::Request) -> Option<u64> {
    if !request.target.starts_with("/mcp") {
        return None;
    }
    let body: Value = serde_json::from_slice(&request.body).ok()?;
    (body["method"] == "tools/call" && body["params"]["name"] == "hold")
        .then(|| body["params"]["arguments"]["secs"].as_u64())
        .flatten()
}

/// The answer to a request, and the milliseconds to wait before sending it.
fn answer(request: &http::Request, shared: &Mutex<Shared>) -> (u16, &'static str, Vec<u8>, u64) {
    let mut late = 0;
    let (status, kind, body) = respond(request, shared, &mut late);
    (status, kind, body, late)
}

fn respond(
    request: &http::Request,
    shared: &Mutex<Shared>,
    late: &mut u64,
) -> (u16, &'static str, Vec<u8>) {
    const JSON: &str = "application/json";
    const SSE: &str = "text/event-stream";
    let mut shared = shared.lock().expect("lock");
    if request.method == "CONNECT" {
        shared.connects.push(request.target.clone());
        return (403, JSON, Vec::new());
    }
    let path = request
        .target
        .split('?')
        .next()
        .unwrap_or_default()
        .to_owned();
    let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
    if path.starts_with("/mcp") {
        return match request.method.as_str() {
            "POST" => mcp(request, body, &mut shared),
            _ => (405, JSON, Vec::new()),
        };
    }
    if request.method != "POST" {
        return (404, JSON, Vec::new());
    }
    if path.ends_with("/count_tokens") {
        return (
            200,
            JSON,
            json!({ "input_tokens": 1000 }).to_string().into_bytes(),
        );
    }
    let anthropic = path.ends_with("/messages");
    let openai = path.ends_with("/responses");
    let gemini = path.contains(":streamGenerateContent") || path.contains(":generateContent");
    if !anthropic && !openai && !gemini {
        return (404, JSON, Vec::new());
    }
    if anthropic && body["stream"] != true {
        // Side requests, such as a title, are answered without using the queue.
        let message = json!({
            "id": "msg_side", "type": "message", "role": "assistant", "model": body["model"],
            "content": [{ "type": "text", "text": "ok" }], "stop_reason": "end_turn",
            "stop_sequence": null, "usage": { "input_tokens": 1, "output_tokens": 1 },
        });
        return (200, JSON, message.to_string().into_bytes());
    }
    if anthropic && asks_for_a_session_title(&body) {
        let title = Reply::Text(json!({ "title": "Test session" }).to_string());
        return (200, SSE, anthropic_stream(&title, &body["model"], 0));
    }
    if gemini && path.contains("flash-lite") {
        // Antigravity sends a background title request to flash-lite; answer it without consuming
        // the test's reply queue.
        let side = gemini_candidate(&Reply::Text("ok".into()), 0);
        return if path.contains(":streamGenerateContent") {
            (200, SSE, format!("data: {side}\n\n").into_bytes())
        } else {
            (200, JSON, side.to_string().into_bytes())
        };
    }
    shared.requests.push(Recorded {
        path: path.clone(),
        headers: request.headers.clone(),
        body: body.clone(),
    });
    shared.next_id += 1;
    let n = shared.next_id;
    let mut system = String::new();
    strings(&body["system"], &mut system);
    strings(&body["instructions"], &mut system);
    strings(&body["systemInstruction"], &mut system);
    let mut first = String::new();
    if let Some(message) = body["messages"]
        .as_array()
        .or_else(|| body["contents"].as_array())
        .and_then(|m| m.first())
    {
        strings(message, &mut first);
    }
    let Shared {
        asked,
        routed,
        replies,
        ..
    } = &mut *shared;
    let queue = match asked
        .iter_mut()
        .find(|(marker, q)| first.contains(marker.as_str()) && !q.is_empty())
    {
        Some((_, queue)) => queue,
        None => match routed
            .iter_mut()
            .find(|(marker, _)| system.contains(marker.as_str()))
        {
            Some((_, queue)) => queue,
            None => replies,
        },
    };
    let Some(reply) = queue.pop_front() else {
        let error = json!({ "error": { "type": "x100_fake", "message": "the fake provider has no reply queued" } });
        return (400, JSON, error.to_string().into_bytes());
    };
    let reply = match reply {
        Reply::After(ms, reply) => {
            *late = ms;
            *reply
        }
        reply => reply,
    };
    let reply = fill(reply, &body);
    let model = body["model"].clone();
    match (reply, anthropic, gemini) {
        (Reply::Status(status), true, _) => (status, JSON, anthropic_error(status)),
        (Reply::Status(status), _, true) => (status, JSON, gemini_error(status)),
        (Reply::Status(status), false, false) => (status, JSON, openai_error(status)),
        (reply, true, _) => (200, SSE, anthropic_stream(&reply, &model, n)),
        (reply, _, true) => (200, SSE, gemini_stream(&reply, n)),
        (reply, false, false) => (200, SSE, openai_stream(&reply, &model, n)),
    }
}

fn asks_for_a_session_title(body: &Value) -> bool {
    let mut first = String::new();
    if let Some(message) = body["messages"].as_array().and_then(|m| m.first()) {
        strings(message, &mut first);
    }
    body["stream"] == true
        && body["tools"].as_array().is_none_or(Vec::is_empty)
        && first.contains("<session>")
        && first.contains("Write the title in")
}

/// Every string in `value`, in order and decoded, so a tool's result reads as the model sees it.
fn strings(value: &Value, out: &mut String) {
    match value {
        Value::String(s) => {
            out.push_str(s);
            out.push('\n');
        }
        Value::Array(a) => a.iter().for_each(|v| strings(v, out)),
        Value::Object(m) => m.values().for_each(|v| strings(v, out)),
        _ => {}
    }
}

/// `reply` with each `{{last:PREFIX}}` in a tool's input replaced by the id after the last
/// `PREFIX` in the request.
fn fill(reply: Reply, body: &Value) -> Reply {
    let Reply::Tool { name, input } = reply else {
        return reply;
    };
    let mut said = String::new();
    for part in [
        "system",
        "instructions",
        "systemInstruction",
        "messages",
        "input",
        "contents",
    ] {
        strings(&body[part], &mut said);
    }
    Reply::Tool {
        name,
        input: fill_value(input, &said),
    }
}

fn fill_value(value: Value, said: &str) -> Value {
    match value {
        Value::String(s) => match s.strip_prefix("{{last:").and_then(|p| p.strip_suffix("}}")) {
            Some(prefix) => {
                let id = said.rfind(prefix).map_or(String::new(), |at| {
                    said[at + prefix.len()..]
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .collect()
                });
                Value::String(id)
            }
            None => Value::String(s),
        },
        Value::Array(a) => Value::Array(a.into_iter().map(|v| fill_value(v, said)).collect()),
        Value::Object(m) => Value::Object(
            m.into_iter()
                .map(|(k, v)| (k, fill_value(v, said)))
                .collect(),
        ),
        other => other,
    }
}

fn mcp(request: &http::Request, body: Value, shared: &mut Shared) -> (u16, &'static str, Vec<u8>) {
    let method = body["method"].as_str().unwrap_or_default().to_owned();
    shared.mcp.push(McpCall {
        method: method.clone(),
        authorization: request.header("authorization").map(str::to_owned),
        params: body["params"].clone(),
    });
    let Some(id) = body.get("id").cloned() else {
        return (202, "application/json", Vec::new());
    };
    let reply = match method.as_str() {
        "initialize" => json!({ "jsonrpc": "2.0", "id": id, "result": {
            "protocolVersion": body["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "x100", "version": "0" },
        }}),
        "tools/list" => json!({ "jsonrpc": "2.0", "id": id, "result": { "tools": [{
            "name": "ping",
            "description": "Answers pong.",
            "inputSchema": { "type": "object", "properties": { "msg": { "type": "string" } } },
        }, {
            "name": "hold",
            "description": "Answers after `secs` seconds.",
            "inputSchema": { "type": "object", "properties": { "secs": { "type": "integer" } } },
        }]}}),
        "tools/call" if body["params"]["name"] == "hold" => {
            json!({ "jsonrpc": "2.0", "id": id, "result": {
                "content": [{ "type": "text", "text": "held" }],
            }})
        }
        "tools/call" => json!({ "jsonrpc": "2.0", "id": id, "result": {
            "content": [{ "type": "text", "text": "pong" }],
        }}),
        _ => {
            json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "not found" } })
        }
    };
    (200, "application/json", reply.to_string().into_bytes())
}

fn event(name: &str, data: &Value) -> String {
    format!("event: {name}\ndata: {data}\n\n")
}

fn anthropic_stream(reply: &Reply, model: &Value, n: u64) -> Vec<u8> {
    let mut out = event(
        "message_start",
        &json!({ "type": "message_start", "message": {
            "id": format!("msg_{n}"), "type": "message", "role": "assistant", "model": model,
            "content": [], "stop_reason": null, "stop_sequence": null,
            "usage": {
                "input_tokens": REPLY_INPUT, "output_tokens": 1,
                "cache_creation_input_tokens": REPLY_CACHE_WRITE,
                "cache_read_input_tokens": REPLY_CACHE_READ,
            },
        }}),
    );
    let (block, delta, stop) = match reply {
        Reply::Tool { name, input } => (
            json!({ "type": "tool_use", "id": format!("toolu_{n}"), "name": name, "input": {} }),
            json!({ "type": "input_json_delta", "partial_json": input.to_string() }),
            "tool_use",
        ),
        Reply::Text(text) | Reply::Compaction(text) => (
            json!({ "type": "text", "text": "" }),
            json!({ "type": "text_delta", "text": text }),
            "end_turn",
        ),
        Reply::Freeform { name, input } => (
            json!({ "type": "tool_use", "id": format!("toolu_{n}"), "name": name, "input": {} }),
            json!({ "type": "input_json_delta", "partial_json": json!({ "input": input }).to_string() }),
            "tool_use",
        ),
        Reply::Status(_) => unreachable!("errors are not streamed"),
        Reply::Blocks(blocks) => return anthropic_blocks(blocks, model, n),
        Reply::After(..) => unreachable!("a delay is taken off before the reply is sent"),
    };
    out += &event(
        "content_block_start",
        &json!({ "type": "content_block_start", "index": 0, "content_block": block }),
    );
    out += &event(
        "content_block_delta",
        &json!({ "type": "content_block_delta", "index": 0, "delta": delta }),
    );
    out += &event(
        "content_block_stop",
        &json!({ "type": "content_block_stop", "index": 0 }),
    );
    out += &event(
        "message_delta",
        &json!({
            "type": "message_delta",
            "delta": { "stop_reason": stop, "stop_sequence": null },
            "usage": { "output_tokens": REPLY_OUTPUT },
        }),
    );
    out += &event("message_stop", &json!({ "type": "message_stop" }));
    out.into_bytes()
}

/// A message of several blocks. A block's id is made from the message's and its place in it.
fn anthropic_blocks(blocks: &[Block], model: &Value, n: u64) -> Vec<u8> {
    let mut out = event(
        "message_start",
        &json!({ "type": "message_start", "message": {
            "id": format!("msg_{n}"), "type": "message", "role": "assistant", "model": model,
            "content": [], "stop_reason": null, "stop_sequence": null,
            "usage": {
                "input_tokens": REPLY_INPUT, "output_tokens": 1,
                "cache_creation_input_tokens": REPLY_CACHE_WRITE,
                "cache_read_input_tokens": REPLY_CACHE_READ,
            },
        }}),
    );
    let mut calls = false;
    for (index, block) in blocks.iter().enumerate() {
        let (start, delta) = match block {
            Block::Text(text) => (
                json!({ "type": "text", "text": "" }),
                json!({ "type": "text_delta", "text": text }),
            ),
            Block::Thinking(text) => (
                json!({ "type": "thinking", "thinking": "", "signature": "" }),
                json!({ "type": "thinking_delta", "thinking": text }),
            ),
            Block::RedactedThinking(data) => (
                json!({ "type": "redacted_thinking", "data": data }),
                json!({ "type": "text_delta", "text": "" }),
            ),
            Block::Tool { name, input } => {
                calls = true;
                (
                    json!({ "type": "tool_use", "id": format!("toolu_{n}_{index}"), "name": name, "input": {} }),
                    json!({ "type": "input_json_delta", "partial_json": input.to_string() }),
                )
            }
        };
        out += &event(
            "content_block_start",
            &json!({ "type": "content_block_start", "index": index, "content_block": start }),
        );
        if !matches!(block, Block::RedactedThinking(_)) {
            out += &event(
                "content_block_delta",
                &json!({ "type": "content_block_delta", "index": index, "delta": delta }),
            );
        }
        out += &event(
            "content_block_stop",
            &json!({ "type": "content_block_stop", "index": index }),
        );
    }
    out += &event(
        "message_delta",
        &json!({
            "type": "message_delta",
            "delta": { "stop_reason": if calls { "tool_use" } else { "end_turn" }, "stop_sequence": null },
            "usage": { "output_tokens": REPLY_OUTPUT },
        }),
    );
    out += &event("message_stop", &json!({ "type": "message_stop" }));
    out.into_bytes()
}

fn anthropic_error(status: u16) -> Vec<u8> {
    let kind = match status {
        401 => "authentication_error",
        403 => "permission_error",
        429 => "rate_limit_error",
        529 => "overloaded_error",
        400 => "invalid_request_error",
        _ => "api_error",
    };
    json!({ "type": "error", "error": { "type": kind, "message": format!("fake {kind}") } })
        .to_string()
        .into_bytes()
}

fn openai_stream(reply: &Reply, model: &Value, n: u64) -> Vec<u8> {
    let response = json!({ "id": format!("resp_{n}"), "object": "response", "created_at": 1,
        "status": "in_progress", "model": model, "output": [] });
    let mut out = event(
        "response.created",
        &json!({ "type": "response.created", "response": response }),
    );
    let item = match reply {
        Reply::Text(text) => {
            let id = format!("msg_{n}");
            let started = json!({ "type": "message", "id": id, "status": "in_progress", "role": "assistant", "content": [] });
            out += &event(
                "response.output_item.added",
                &json!({ "type": "response.output_item.added", "output_index": 0, "item": started }),
            );
            out += &event(
                "response.output_text.delta",
                &json!({
                    "type": "response.output_text.delta", "item_id": id, "output_index": 0, "content_index": 0, "delta": text,
                }),
            );
            json!({ "type": "message", "id": id, "status": "completed", "role": "assistant",
                "content": [{ "type": "output_text", "text": text, "annotations": [] }] })
        }
        Reply::Tool { name, input } => json!({ "type": "function_call", "id": format!("fc_{n}"),
            "call_id": format!("call_{n}"), "name": name, "arguments": input.to_string(), "status": "completed" }),
        Reply::Compaction(content) => {
            json!({ "type": "compaction", "id": format!("cmp_{n}"), "encrypted_content": content })
        }
        Reply::Freeform { name, input } => {
            json!({ "type": "custom_tool_call", "id": format!("ctc_{n}"),
            "call_id": format!("call_{n}"), "name": name, "input": input, "status": "completed" })
        }
        Reply::Status(_) => unreachable!("errors are not streamed"),
        Reply::Blocks(_) => unreachable!("blocks are Anthropic's"),
        Reply::After(..) => unreachable!("a delay is taken off before the reply is sent"),
    };
    if !matches!(reply, Reply::Text(_)) {
        out += &event(
            "response.output_item.added",
            &json!({ "type": "response.output_item.added", "output_index": 0, "item": item }),
        );
    }
    out += &event(
        "response.output_item.done",
        &json!({ "type": "response.output_item.done", "output_index": 0, "item": item }),
    );
    let done = json!({ "id": format!("resp_{n}"), "object": "response", "created_at": 1,
        "status": "completed", "model": model, "output": [item],
        "usage": {
            "input_tokens": REPLY_INPUT + REPLY_CACHE_READ,
            "input_tokens_details": { "cached_tokens": REPLY_CACHE_READ },
            "output_tokens": REPLY_OUTPUT,
            "output_tokens_details": { "reasoning_tokens": 0 },
            "total_tokens": REPLY_INPUT + REPLY_CACHE_READ + REPLY_OUTPUT,
        } });
    out += &event(
        "response.completed",
        &json!({ "type": "response.completed", "response": done }),
    );
    out.into_bytes()
}

fn openai_error(status: u16) -> Vec<u8> {
    json!({ "error": { "type": "fake", "code": format!("fake_{status}"), "message": format!("fake error {status}") } })
        .to_string()
        .into_bytes()
}

fn gemini_candidate(reply: &Reply, n: u64) -> Value {
    let part = match reply {
        Reply::Text(text) | Reply::Compaction(text) => json!({ "text": text }),
        Reply::Tool { name, input } => json!({
            "functionCall": {
                "id": format!("call_{n}"),
                "name": name,
                "args": input,
            }
        }),
        Reply::Freeform { name, input } => json!({
            "functionCall": {
                "id": format!("call_{n}"),
                "name": name,
                "args": { "input": input },
            }
        }),
        Reply::Status(_) => unreachable!("errors are not streamed"),
        Reply::Blocks(_) => unreachable!("blocks are Anthropic's"),
        Reply::After(..) => unreachable!("a delay is taken off before the reply is sent"),
    };
    json!({
        "candidates": [{
            "content": { "role": "model", "parts": [part] },
            "finishReason": "STOP",
            "index": 0,
        }],
        "usageMetadata": {
            "promptTokenCount": REPLY_INPUT + REPLY_CACHE_READ,
            "cachedContentTokenCount": REPLY_CACHE_READ,
            "candidatesTokenCount": REPLY_OUTPUT,
            "totalTokenCount": REPLY_INPUT + REPLY_CACHE_READ + REPLY_OUTPUT,
        },
    })
}

fn gemini_stream(reply: &Reply, n: u64) -> Vec<u8> {
    format!("data: {}\n\n", gemini_candidate(reply, n)).into_bytes()
}

fn gemini_error(status: u16) -> Vec<u8> {
    let rpc_status = match status {
        401 => "UNAUTHENTICATED",
        403 => "PERMISSION_DENIED",
        429 => "RESOURCE_EXHAUSTED",
        503 => "UNAVAILABLE",
        400 => "INVALID_ARGUMENT",
        _ => "INTERNAL",
    };
    json!({
        "error": {
            "code": status,
            "message": format!("fake error {status}"),
            "status": rpc_status,
        }
    })
    .to_string()
    .into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(first: &str, tools: Value) -> Value {
        json!({
            "stream": true,
            "tools": tools,
            "messages": [{ "role": "user", "content": [{ "type": "text", "text": first }] }],
        })
    }

    fn pasted(first: &str, tools: Value) -> Value {
        request(
            &format!("<system-reminder>\n{first}\n</system-reminder>"),
            tools,
        )
    }

    #[test]
    fn a_title_request_is_told_from_a_turn() {
        let title = "<session>\nTouch a file.\n</session>\n\nWrite the title in the predominant language of the session.";
        assert!(asks_for_a_session_title(&request(title, json!([]))));
        assert!(!asks_for_a_session_title(&request(
            title,
            json!([{ "name": "Bash" }])
        )));
        assert!(asks_for_a_session_title(&pasted(title, json!([]))));
        assert!(!asks_for_a_session_title(&request(
            "Touch a file.",
            json!([])
        )));
    }
}
