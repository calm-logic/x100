use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::oneshot;
use x100_core::capacity::UsageWindow;
use x100_core::harness::ProviderFailure;
use x100_core::id::InboxItemId;
use x100_core::ledger::CostBasis;
use x100_core::money::{Money, Price, Usage};
use x100_core::run::Lease;
use x100_core::run::{ContextFill, Failure};
use x100_core::thread::{SubEnd, bound_output};

use super::children::Children;
use super::held::Held;
use super::slow_checks::SlowChecks;
use super::transcript::Transcript;
use crate::claude::rows::Said;
use crate::failure::{classify_claude, is_prompt_too_long};
use crate::handle::InputError;
use crate::harness::LoginPlace;
use crate::limits::{self, looks_like_usage_limit, window_name};
use crate::output::{ConnectionOutput, Decision, PermissionId, PermissionRequest, Spent, TurnEnd};
use crate::protocol::{Effects, HookCall, Input, Key, Protocol, Ready};
use crate::source::Sources;
use crate::terminal::pty::Screen;
use crate::terminal::{Reported, Status};

const START_LIMIT: Duration = Duration::from_secs(60);
const HOOK_GRACE: Duration = Duration::from_secs(5);
const ENTER_AFTER_PASTE: Duration = Duration::from_millis(250);
const ROWS_EVERY: Duration = Duration::from_millis(50);
const ROWS_TRIES: u32 = 100;
const CHILD_EVERY: Duration = Duration::from_millis(250);
const ENTER_AFTER_COMMAND: Duration = Duration::from_millis(500);
const WAKE_MARGIN: Duration = Duration::from_secs(60);
const SHORTEST_WAKE: f64 = 60.0;
const LONGEST_WAKE: f64 = 3600.0;
const COMMAND_SHOWN: usize = 200;
const LONGEST_ANSWER: usize = 9_000;

#[derive(Debug, Clone, Copy)]
struct PendingWake {
    set: Duration,
    delay: Duration,
}

impl PendingWake {
    fn is_due(self, now: Duration) -> bool {
        now >= self.set + self.delay
    }

    fn longest_wait(self) -> Duration {
        self.delay + WAKE_MARGIN
    }

    fn left(self, now: Duration) -> Option<Duration> {
        let until = self.set + self.longest_wait();
        (now < until).then(|| until - now)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Turn,
    Compaction,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Waiting {
    Start,
    Hook { turn: u64, error: Option<String> },
    Rows { want: String, tries: u32 },
    Calls { tries: u32 },
    Children,
    Wake { turn: u64 },
}

pub(crate) struct Setup {
    pub lease: Lease,
    pub version: String,
    pub warnings: Vec<String>,
    pub session: String,
    pub initial_context: String,
    pub price: Price,
    pub window: u64,
    pub status: PathBuf,
    pub login: (LoginPlace, PathBuf),
}

pub(crate) struct ClaudeTerminal {
    setup: Setup,
    pending_initial: Option<String>,
    idle: bool,
    ready: bool,
    phase: Option<Phase>,
    turn: u64,
    compact_seq: u64,
    interrupting: bool,
    background: bool,
    work_running: bool,
    pending_wake: Option<PendingWake>,
    ending_monitors: HashSet<String>,
    waiting: Option<Waiting>,
    transcript: Option<Transcript>,
    children: Children,
    held: Held,
    last_text: Option<String>,
    asked: HashMap<String, oneshot::Sender<Value>>,
    next_ask: u64,
    sources: Sources,
    screen: Screen,
    slow_checks: SlowChecks,
    steers: Vec<String>,
}

impl ClaudeTerminal {
    pub(crate) fn new(setup: Setup, screen: Screen) -> Self {
        let pending_initial =
            (!setup.initial_context.is_empty()).then(|| setup.initial_context.clone());
        Self {
            pending_initial,
            idle: false,
            ready: false,
            phase: None,
            turn: 0,
            compact_seq: 0,
            interrupting: false,
            background: false,
            work_running: false,
            pending_wake: None,
            ending_monitors: HashSet::new(),
            waiting: None,
            transcript: None,
            children: Children::new(),
            held: Held::default(),
            last_text: None,
            asked: HashMap::new(),
            next_ask: 0,
            sources: Sources::new(setup.lease),
            screen,
            setup,
            slow_checks: SlowChecks::default(),
            steers: Vec::new(),
        }
    }

    #[cfg(test)]
    pub(super) fn set_clock(&mut self, now: Box<dyn Fn() -> Duration + Send>) {
        self.children = Children::with_clock(now);
    }

    fn own_source(&self, tag: &str) -> Option<String> {
        let scope = format!("claude:{}", self.setup.session);
        Some(self.sources.of_lease(&scope, tag))
    }

    fn wait(&mut self, waiting: Waiting, after: Duration, fx: &mut Effects) {
        self.waiting = Some(waiting);
        fx.wake_after = Some(after);
    }

    fn maybe_ready(&mut self, fx: &mut Effects) {
        if self.ready || !self.idle {
            return;
        }
        self.ready = true;
        self.waiting = None;
        fx.started = Some(Ok(Ready {
            version: self.setup.version.clone(),
            warnings: std::mem::take(&mut self.setup.warnings),
            session: Some(self.setup.session.clone()),
        }));
    }

    fn read_text(&mut self, fx: &mut Effects) {
        let Some(transcript) = &mut self.transcript else {
            return;
        };
        for block in transcript.read().blocks {
            let output = match block.said {
                Said::Text(text) => {
                    self.last_text = Some(text.clone());
                    ConnectionOutput::Text(text)
                }
                Said::Thinking(text) => ConnectionOutput::Thinking(text),
                Said::Call { id, .. } => {
                    self.held.written(id, fx);
                    continue;
                }
                _ => continue,
            };
            fx.emit(output.placed(None, block.source));
        }
    }

    fn read_children(&mut self, fx: &mut Effects) {
        for output in self.children.poll() {
            self.held.then(output, fx);
        }
    }

    fn watch_files(&mut self, fx: &mut Effects) {
        match self.waiting {
            None | Some(Waiting::Children) if !self.held.is_empty() => {
                self.wait(Waiting::Calls { tries: 1 }, ROWS_EVERY, fx);
            }
            None if self.children.active() => self.wait(Waiting::Children, CHILD_EVERY, fx),
            _ => {}
        }
    }

    fn wait_for_calls(&mut self, tries: u32, fx: &mut Effects) {
        self.read_text(fx);
        if tries >= ROWS_TRIES {
            self.held.release(fx);
        }
        if !self.held.is_empty() {
            self.wait(Waiting::Calls { tries: tries + 1 }, ROWS_EVERY, fx);
        }
    }

    fn spent(&mut self, fx: &mut Effects) -> Option<ContextFill> {
        self.closing(fx);
        let requests = self
            .transcript
            .as_mut()
            .map(Transcript::take_requests)
            .unwrap_or_default();
        if requests.is_empty() {
            let source = self.own_source(&format!("usage:turn:{}", self.turn));
            fx.emit(
                ConnectionOutput::Spent(Spent {
                    usage: Usage::default(),
                    cost: Money::ZERO,
                    basis: CostBasis::Listed,
                })
                .placed(None, source),
            );
            return None;
        }
        for (id, usage) in &requests {
            let source = self.transcript.as_ref().map(|t| t.charge_source(id));
            let spent = Spent {
                usage: *usage,
                cost: self.setup.price.cost(usage),
                basis: CostBasis::Listed,
            };
            fx.emit(ConnectionOutput::Spent(spent).placed(None, source));
        }
        requests.last().map(|(_, r)| ContextFill {
            used: r.all_input() + r.output,
            window: self.setup.window,
        })
    }

    fn report_windows(&mut self, fx: &mut Effects) {
        let Ok(text) = std::fs::read_to_string(&self.setup.status) else {
            return;
        };
        let Ok(status) = serde_json::from_str::<Value>(&text) else {
            return;
        };
        let Some(reported) = status["rate_limits"].as_object() else {
            return;
        };
        let windows: Vec<UsageWindow> = reported
            .iter()
            .filter_map(|(key, w)| {
                let used = w["used_percentage"].as_f64()?;
                Some(limits::window(
                    window_name(key),
                    used,
                    w["resets_at"].as_i64(),
                ))
            })
            .collect();
        if !windows.is_empty() {
            fx.emit(ConnectionOutput::Usage(windows));
        }
    }

    fn end_turn(&mut self, fx: &mut Effects) {
        self.report_windows(fx);
        let interrupted = std::mem::take(&mut self.interrupting);
        self.background = false;
        self.work_running = false;
        self.pending_wake = None;
        self.phase = None;
        self.waiting = None;
        if let Some(context) = self.spent(fx) {
            fx.emit(ConnectionOutput::Context(context));
        }
        fx.emit(ConnectionOutput::TurnEnded(if interrupted {
            TurnEnd::Interrupted
        } else {
            TurnEnd::Completed
        }));
    }

    fn end_when_written(&mut self, want: String, tries: u32, fx: &mut Effects) {
        self.read_text(fx);
        let written =
            want.is_empty() || self.last_text.as_deref().is_some_and(|t| t.trim() == want);
        if written || tries >= ROWS_TRIES {
            if !written {
                let source = self.own_source(&format!("gap:turn:{}", self.turn));
                fx.emit(
                    ConnectionOutput::CaptureGap(
                        "Claude Code's session file did not show the turn's last message; its \
                         usage may be short"
                            .into(),
                    )
                    .placed(None, source),
                );
            }
            self.end_unless_in_background(fx);
        } else {
            self.wait(
                Waiting::Rows {
                    want,
                    tries: tries + 1,
                },
                ROWS_EVERY,
                fx,
            );
        }
    }

    fn running_in_background<'a>(&self, stop: &'a Value) -> Vec<&'a Value> {
        let ends = |t: &Value| match t["type"].as_str() {
            Some("shell") => true,
            Some("monitor") => t["id"]
                .as_str()
                .is_some_and(|id| self.ending_monitors.contains(id)),
            _ => false,
        };
        let waited_on = |t: &Value| t["status"] == "running" && ends(t);
        let tasks = stop["background_tasks"].as_array();
        tasks
            .into_iter()
            .flatten()
            .filter(|t| waited_on(t))
            .collect()
    }

    fn asks_to_stop_servers(
        &self,
        stop: &Value,
        running: &[&Value],
        reply: Option<oneshot::Sender<Value>>,
    ) -> bool {
        let asked_already = stop["stop_hook_active"] == true;
        if running.is_empty() || asked_already || self.interrupting {
            return false;
        }
        let question = json!({ "decision": "block", "reason": still_running(running) });
        reply.is_some_and(|reply| reply.send(question).is_ok())
    }

    fn tell_with_the_result(
        &mut self,
        event: &str,
        reply: Option<oneshot::Sender<Value>>,
        fx: &mut Effects,
    ) {
        let Some(reply) = reply else { return };
        let steers = std::mem::take(&mut self.steers);
        let lines: Vec<String> = steers
            .iter()
            .cloned()
            .chain(self.slow_checks.tell())
            .collect();
        if lines.is_empty() {
            return;
        }
        let answered = reply.send(json!({ "hookSpecificOutput": {
            "hookEventName": event,
            "additionalContext": lines.join("\n\n"),
        }}));
        if answered.is_ok() {
            for steer in steers {
                fx.emit(ConnectionOutput::InputConfirmed(steer));
            }
        }
    }

    fn end_unless_in_background(&mut self, fx: &mut Effects) {
        self.background &= self.work_running || self.wake_limit().is_some();
        if !self.background {
            self.end_turn(fx);
            return;
        }
        self.waiting = None;
        fx.emit(ConnectionOutput::BackgroundWork);
        if let Some(after) = self.wake_limit().filter(|_| !self.work_running) {
            self.wait(Waiting::Wake { turn: self.turn }, after, fx);
        }
    }

    fn wake_limit(&self) -> Option<Duration> {
        self.pending_wake?.left(self.children.now())
    }

    fn fail(&mut self, failure: Failure, fx: &mut Effects) {
        self.background = false;
        self.work_running = false;
        self.pending_wake = None;
        self.phase = None;
        self.waiting = None;
        self.spent(fx);
        fx.emit(ConnectionOutput::Failed(failure));
    }

    fn failure(&self, category: Option<&str>, detail: String) -> Failure {
        if is_prompt_too_long(&detail) {
            return Failure::PromptTooLong { detail };
        }
        let provider = self.classify(category, &detail);
        Failure::Error { detail, provider }
    }

    fn classify(&self, category: Option<&str>, detail: &str) -> Option<ProviderFailure> {
        let said = if looks_like_usage_limit(detail) {
            Some(detail.trim().to_owned())
        } else if category.is_none_or(|c| c == "rate_limit") {
            self.screen
                .text()
                .lines()
                .find(|l| limits::limit_notice(l))
                .map(|l| l.trim().to_owned())
        } else {
            None
        };
        match said {
            Some(said) => Some(ProviderFailure::UsageLimit {
                said,
                resets_at: None,
                backoff: None,
            }),
            None => classify_claude(category, None, detail),
        }
    }

    fn repl_output(response: &Value) -> String {
        ["result", "stdout", "stderr"]
            .iter()
            .map(|key| &response[*key])
            .filter(|part| !part.is_null())
            .map(Self::tool_output)
            .filter(|text| !text.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn tool_output(response: &Value) -> String {
        match response {
            Value::String(s) => s.clone(),
            Value::Array(parts) => parts
                .iter()
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            Value::Object(map) if map.contains_key("stdout") => {
                let mut out = map["stdout"].as_str().unwrap_or_default().to_owned();
                if let Some(err) = map
                    .get("stderr")
                    .and_then(Value::as_str)
                    .filter(|e| !e.is_empty())
                {
                    out.push('\n');
                    out.push_str(err);
                }
                out
            }
            other => other.to_string(),
        }
    }
}

fn wake_delay(input: &Value) -> Option<Duration> {
    if input["stop"] == true {
        return None;
    }
    let seconds = input["delaySeconds"].as_f64()?;
    Some(Duration::from_secs_f64(
        seconds.clamp(SHORTEST_WAKE, LONGEST_WAKE),
    ))
}

const REPL_TOOL: &str = "REPL";
const CALL_INSIDE_A_SCRIPT: &str = "repl_";

fn shown_input(tool: &str, input: &Value) -> Value {
    let mut shown = input.clone();
    if tool != REPL_TOOL {
        return shown;
    }
    if let Some(code) = input["code"].as_str() {
        shown["code"] = Value::String(bound_output(code.to_owned()));
    }
    shown
}

fn still_running(tasks: &[&Value]) -> String {
    let listed: Vec<_> = tasks
        .iter()
        .map(|t| {
            let id = t["id"].as_str().unwrap_or_default();
            let command = t["command"].as_str().unwrap_or_default();
            format!("- {id}: {}", clipped(command))
        })
        .collect();
    format!(
        "Still running in the background:\n{}\nYour turn stays open until these end. Stop each one \
         that never ends by itself, such as a web server or a file watcher, and each one you no \
         longer need. If you are waiting for the rest to finish, end your turn again: you are \
         woken when they end. Do not repeat what you said already.",
        listed.join("\n")
    )
}

pub(super) fn clipped(command: &str) -> String {
    let mut shown: String = command.chars().take(COMMAND_SHOWN).collect();
    if shown.len() < command.len() {
        shown.push('…');
    }
    shown
}

fn ending_monitor<'a>(tool: &str, response: &'a Value) -> Option<&'a str> {
    if tool != "Monitor" || response["persistent"] != false {
        return None;
    }
    response["taskId"].as_str()
}

impl Protocol for ClaudeTerminal {
    fn settled(&self) -> bool {
        self.held.is_empty()
    }

    fn waits_in_background(&self) -> bool {
        self.background
    }

    fn expected_silence(&self) -> Duration {
        self.pending_wake
            .filter(|_| self.background)
            .map_or(Duration::ZERO, PendingWake::longest_wait)
    }

    fn closing(&mut self, fx: &mut Effects) {
        self.read_text(fx);
        self.held.release(fx);
    }

    fn begin(&mut self, fx: &mut Effects) {
        self.wait(Waiting::Start, START_LIMIT, fx);
    }

    fn line(&mut self, _line: &str, _fx: &mut Effects) {}

    fn hook(&mut self, call: HookCall, fx: &mut Effects) {
        let body = &call.body;
        if let (None, Some(path)) = (&self.transcript, body["transcript_path"].as_str()) {
            let (login, link) = &self.setup.login;
            let path = login.here_for(std::path::Path::new(path), link);
            self.children.locate(&path, Some(&login.here));
            self.transcript = Some(Transcript::within(path, &login.here));
        }
        let child = body["agent_id"].as_str().filter(|a| !a.is_empty());
        match (call.event.as_str(), child) {
            ("PreToolUse" | "PostToolUse" | "PostToolUseFailure", Some(_)) => {
                self.read_children(fx);
                self.watch_files(fx);
                return;
            }
            ("Stop" | "PostCompact", Some(_)) => return,
            ("StopFailure", Some(agent)) => {
                let detail = body["last_assistant_message"]
                    .as_str()
                    .or(body["error_details"].as_str())
                    .unwrap_or("the subagent failed")
                    .to_owned();
                self.children.stopped(agent, SubEnd::Failed { detail });
                self.read_children(fx);
                self.watch_files(fx);
                return;
            }
            ("SubagentStart", _) => {
                if let Some(agent) = body["agent_id"].as_str() {
                    self.children.started(agent, body["agent_type"].as_str());
                }
                self.read_children(fx);
                self.watch_files(fx);
                return;
            }
            ("SubagentStop", _) => {
                if let Some(agent) = body["agent_id"].as_str() {
                    self.children
                        .stopped(agent, SubEnd::Completed { summary: None });
                }
                self.read_children(fx);
                self.watch_files(fx);
                return;
            }
            _ => {}
        }
        let tool = body["tool_name"].as_str().unwrap_or_default();
        let call_id = body["tool_use_id"].as_str().unwrap_or_default();
        match call.event.as_str() {
            "PreToolUse" => {
                self.read_text(fx);
                self.children.spawning(call_id, tool, &body["tool_input"]);
                let source = (!call_id.is_empty())
                    .then(|| format!("claude:{}:call:{call_id}", self.setup.session));
                let shown = ConnectionOutput::ToolCall {
                    id: call_id.to_owned(),
                    name: tool.to_owned(),
                    input: shown_input(tool, &body["tool_input"]),
                };
                self.held.call(call_id, shown.placed(None, source), fx);
            }
            "PostToolUse" | "PostToolUseFailure" => {
                if let ("Bash", Some(command), Some(took)) = (
                    tool,
                    body["tool_input"]["command"].as_str(),
                    body["duration_ms"].as_u64(),
                ) {
                    self.slow_checks.ran(command, Duration::from_millis(took));
                }
                if !call_id.starts_with(CALL_INSIDE_A_SCRIPT) {
                    self.tell_with_the_result(&call.event, call.reply, fx);
                }
                let is_error = call.event == "PostToolUseFailure";
                let output = if is_error {
                    Self::tool_output(&body["error"])
                } else {
                    self.children.spawned(call_id, tool, &body["tool_response"]);
                    if let Some(task) = ending_monitor(tool, &body["tool_response"]) {
                        self.ending_monitors.insert(task.to_owned());
                    }
                    if tool == "ScheduleWakeup" {
                        let set = self.children.now();
                        self.pending_wake =
                            wake_delay(&body["tool_input"]).map(|delay| PendingWake { set, delay });
                    }
                    let response = &body["tool_response"];
                    if tool == REPL_TOOL && response.is_object() {
                        Self::repl_output(response)
                    } else {
                        Self::tool_output(response)
                    }
                };
                let source = (!call_id.is_empty())
                    .then(|| format!("claude:{}:result:{call_id}", self.setup.session));
                let result = ConnectionOutput::ToolResult {
                    id: call_id.to_owned(),
                    output,
                    is_error,
                };
                self.read_text(fx);
                self.held.then(result.placed(None, source), fx);
                self.read_children(fx);
                self.watch_files(fx);
            }
            "PermissionRequest" => {
                let Some(reply) = call.reply else { return };
                self.next_ask += 1;
                let id = format!("hook-{}", self.next_ask);
                self.asked.insert(id.clone(), reply);
                let request = ConnectionOutput::PermissionRequest(PermissionRequest {
                    id: PermissionId(id),
                    tool: body["tool_name"].as_str().unwrap_or_default().to_owned(),
                    input: body["tool_input"].clone(),
                });
                self.held.then(request, fx);
            }
            "Stop" if self.phase == Some(Phase::Turn) => {
                let running = self.running_in_background(body);
                self.work_running = !running.is_empty();
                if self.asks_to_stop_servers(body, &running, call.reply) {
                    self.background = false;
                    self.waiting = None;
                    self.read_text(fx);
                } else {
                    self.background = self.work_running || self.wake_limit().is_some();
                    let want = body["last_assistant_message"]
                        .as_str()
                        .unwrap_or_default()
                        .trim()
                        .to_owned();
                    self.end_when_written(want, 0, fx);
                }
            }
            "StopFailure" if self.phase.is_some() => {
                let detail = body["last_assistant_message"]
                    .as_str()
                    .or(body["error_details"].as_str())
                    .unwrap_or("the turn failed")
                    .to_owned();
                let failure = self.failure(body["error"].as_str(), detail);
                self.fail(failure, fx);
            }
            "PostCompact" if self.phase == Some(Phase::Compaction) => {
                self.phase = None;
                self.waiting = None;
                self.spent(fx);
                fx.emit(ConnectionOutput::Compacted);
            }
            "PostCompact" => {
                self.compact_seq += 1;
                let trigger = body["trigger"].as_str().unwrap_or("auto");
                let summary = body["compact_summary"].as_str().filter(|s| !s.is_empty());
                let detail = match summary {
                    Some(s) => format!("compacted ({trigger}): {s}"),
                    None => format!("compacted ({trigger})"),
                };
                let source = self.own_source(&format!("compact:{}", self.compact_seq));
                fx.emit(ConnectionOutput::CompactionBoundary(detail).placed(None, source));
            }
            _ => {}
        }
        self.watch_files(fx);
    }

    fn reported(&mut self, report: &Reported, fx: &mut Effects) {
        let Reported::Status { state, message } = report else {
            return;
        };
        match state {
            Status::Idle | Status::Done => {
                self.idle = true;
                self.maybe_ready(fx);
                let ending = matches!(self.waiting, Some(Waiting::Rows { .. }));
                if self.phase != Some(Phase::Turn) || ending || self.background {
                    return;
                }
                if self.interrupting {
                    self.end_turn(fx);
                } else {
                    let turn = self.turn;
                    self.wait(Waiting::Hook { turn, error: None }, HOOK_GRACE, fx);
                }
            }
            Status::Error
                if self.phase == Some(Phase::Turn)
                    && !matches!(self.waiting, Some(Waiting::Rows { .. })) =>
            {
                let turn = self.turn;
                let error = Some(message.clone().unwrap_or_else(|| "the turn failed".into()));
                self.wait(Waiting::Hook { turn, error }, HOOK_GRACE, fx);
            }
            Status::Blocked(kind) if kind == "auth" => {
                let detail = message
                    .clone()
                    .unwrap_or_else(|| "Claude Code asks for a login".into());
                self.fail(
                    Failure::Error {
                        detail,
                        provider: Some(ProviderFailure::KeyRefused),
                    },
                    fx,
                );
            }
            Status::Blocked(kind) => {
                let source = self.own_source(&format!("blocked:{}:{kind}", self.turn));
                fx.emit(
                    ConnectionOutput::Warning(format!(
                        "Claude Code is waiting on its terminal for a {kind}: {}",
                        message.as_deref().unwrap_or_default()
                    ))
                    .placed(None, source),
                );
            }
            Status::Working => {
                self.idle = false;
                let names_the_work_waited_on = self.background && message.is_some();
                if names_the_work_waited_on {
                    return;
                }
                let was_waiting = std::mem::take(&mut self.background);
                let work_may_have_resumed_it = std::mem::take(&mut self.work_running);
                if was_waiting {
                    let now = self.children.now();
                    self.pending_wake = self
                        .pending_wake
                        .filter(|wake| work_may_have_resumed_it && !wake.is_due(now));
                }
            }
            Status::Error | Status::Clear => {}
        }
    }

    fn wake(&mut self, fx: &mut Effects) {
        match self.waiting.take() {
            Some(Waiting::Start) if !self.ready => {
                let detail = format!(
                    "Claude Code did not show its prompt within {START_LIMIT:?}; its screen:\n{}",
                    self.screen.text()
                );
                fx.emit(ConnectionOutput::Failed(self.failure(None, detail)));
            }
            Some(Waiting::Rows { want, tries }) if self.phase == Some(Phase::Turn) => {
                self.end_when_written(want, tries, fx);
            }
            Some(Waiting::Calls { tries }) => self.wait_for_calls(tries, fx),
            Some(Waiting::Wake { turn }) if turn == self.turn && self.background => {
                self.end_unless_in_background(fx);
            }
            Some(Waiting::Hook { turn, error }) if turn == self.turn && self.phase.is_some() => {
                match error {
                    None => {
                        let source = self.own_source(&format!("warn:no_stop:{}", self.turn));
                        fx.emit(
                            ConnectionOutput::Warning(
                                "Claude Code's Stop hook did not come; the turn was ended when \
                                 its terminal reported it done"
                                    .into(),
                            )
                            .placed(None, source),
                        );
                        self.end_turn(fx);
                    }
                    Some(detail) => {
                        let failure = self.failure(None, detail);
                        self.fail(failure, fx);
                    }
                }
            }
            _ => {}
        }
        self.read_children(fx);
        self.watch_files(fx);
    }

    fn steer(
        &mut self,
        _items: Vec<InboxItemId>,
        text: String,
        _fx: &mut Effects,
    ) -> Result<(), InputError> {
        if self.phase != Some(Phase::Turn) || self.background {
            return Err(InputError::NotInTurn);
        }
        let queued: usize = self.steers.iter().map(|s| s.chars().count()).sum();
        if queued + text.chars().count() > LONGEST_ANSWER {
            return Err(InputError::Unsupported("steer with so long a text"));
        }
        self.steers.push(text);
        Ok(())
    }

    fn input(&mut self, input: Input, fx: &mut Effects) -> Result<(), InputError> {
        match input {
            Input::Turn(text) => {
                self.phase = Some(Phase::Turn);
                self.turn += 1;
                self.idle = false;
                self.slow_checks = SlowChecks::default();
                self.steers.clear();
                let text = crate::protocol::turn_text(&mut self.pending_initial, text);
                let text = text.replace('\x1b', "");
                let mut paste = b"\x1b[200~".to_vec();
                paste.extend_from_slice(text.as_bytes());
                paste.extend_from_slice(b"\x1b[201~");
                fx.keys.extend([
                    Key::Bytes(paste),
                    Key::Pause(ENTER_AFTER_PASTE),
                    Key::Bytes(b"\r".to_vec()),
                ]);
                fx.emit(ConnectionOutput::SteerReady(self.turn as u32));
            }
            Input::Compact => {
                self.phase = Some(Phase::Compaction);
                fx.keys.extend([
                    Key::Bytes(b"/compact".to_vec()),
                    Key::Pause(ENTER_AFTER_COMMAND),
                    Key::Bytes(b"\r".to_vec()),
                ]);
            }
            Input::Interrupt => {
                self.interrupting = true;
                fx.keys.push(Key::Bytes(b"\x1b".to_vec()));
                if self.background {
                    self.end_turn(fx);
                }
            }
            Input::Answer(PermissionId(id), decision) => {
                let Some(reply) = self.asked.remove(&id) else {
                    return Err(InputError::NoSuchRequest(PermissionId(id)));
                };
                let decision = match decision {
                    Decision::Allow => json!({ "behavior": "allow" }),
                    Decision::Deny { reason } => json!({ "behavior": "deny", "message": reason }),
                };
                let _ = reply.send(json!({
                    "hookSpecificOutput": {
                        "hookEventName": "PermissionRequest",
                        "decision": decision,
                    }
                }));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;
    use crate::terminal::Size;

    #[test]
    fn the_windows_are_passed_on_at_every_turn_end() {
        let dir = tempfile::tempdir().unwrap();
        let status = dir.path().join("status.json");
        let price = crate::claude::models()[5].levels[0].1;
        let setup = Setup {
            lease: Lease::first(x100_core::id::RunId::from_u128(1)),
            version: "2.1.322".into(),
            warnings: Vec::new(),
            session: "s".into(),
            initial_context: String::new(),
            price,
            window: 1_000_000,
            status: status.clone(),
            login: (LoginPlace::same(dir.path()), dir.path().join("link")),
        };
        let mut claude = ClaudeTerminal::new(setup, Screen::blank(Size::default()));
        let turn = |claude: &mut ClaudeTerminal, seven_day: u64| {
            let reported = json!({ "rate_limits": {
                "five_hour": { "resets_at": 1794480600, "used_percentage": 67 },
                "seven_day": { "resets_at": 1794891600, "used_percentage": seven_day },
            }});
            std::fs::write(&status, reported.to_string()).unwrap();
            let mut fx = Effects::default();
            claude.input(Input::Turn("go".into()), &mut fx).unwrap();
            let stop = HookCall {
                event: "Stop".into(),
                body: json!({ "last_assistant_message": "" }),
                reply: None,
            };
            claude.hook(stop, &mut fx);
            assert_eq!(
                fx.emit.last(),
                Some(&ConnectionOutput::TurnEnded(TurnEnd::Completed))
            );
            fx.emit
                .into_iter()
                .filter_map(|o| match o {
                    ConnectionOutput::Usage(w) => Some(w),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let window = |name: &str, used: u8, resets: u64| UsageWindow {
            name: name.into(),
            used: x100_core::money::Percent::new(used).unwrap(),
            resets_at: Some(x100_core::time::Timestamp::from_millis(resets * 1000)),
            models: None,
        };
        assert_eq!(
            turn(&mut claude, 70),
            vec![vec![
                window("5-hour", 67, 1794480600),
                window("7-day", 70, 1794891600),
            ]]
        );
        assert_eq!(turn(&mut claude, 70).len(), 1, "unchanged, and heard again");
        let said = turn(&mut claude, 92);
        assert_eq!(said.len(), 1, "{said:?}");
        assert_eq!(said[0][1], window("7-day", 92, 1794891600));
    }

    fn mid_turn(screen: &str) -> (ClaudeTerminal, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let price = crate::claude::models()[5].levels[0].1;
        let setup = Setup {
            lease: Lease::first(x100_core::id::RunId::from_u128(1)),
            version: "2.1.322".into(),
            warnings: Vec::new(),
            session: "s".into(),
            initial_context: String::new(),
            price,
            window: 200_000,
            status: dir.path().join("status.json"),
            login: (LoginPlace::same(dir.path()), dir.path().join("link")),
        };
        let mut claude = ClaudeTerminal::new(setup, Screen::showing(Size::default(), screen));
        claude
            .input(Input::Turn("go".into()), &mut Effects::default())
            .unwrap();
        (claude, dir)
    }

    fn hook(claude: &mut ClaudeTerminal, event: &str, body: Value) -> Vec<ConnectionOutput> {
        let mut fx = Effects::default();
        let call = HookCall {
            event: event.into(),
            body,
            reply: None,
        };
        claude.hook(call, &mut fx);
        fx.emit
    }

    fn stop_failure(
        claude: &mut ClaudeTerminal,
        error: Option<&str>,
        said: &str,
    ) -> Vec<ConnectionOutput> {
        let body = json!({ "error": error, "last_assistant_message": said });
        hook(claude, "StopFailure", body)
    }

    fn stop_with(claude: &mut ClaudeTerminal, background: Value) -> Vec<ConnectionOutput> {
        let body = json!({ "last_assistant_message": "", "background_tasks": background });
        hook(claude, "Stop", body)
    }

    fn monitor_started(claude: &mut ClaudeTerminal, persistent: bool) {
        let timeout = if persistent { 0 } else { 300_000 };
        let body = json!({
            "tool_name": "Monitor",
            "tool_use_id": "toolu_1",
            "tool_input": { "command": "cargo test", "description": "watch", "persistent": persistent },
            "tool_response": { "persistent": persistent, "taskId": "b2", "timeoutMs": timeout },
        });
        hook(claude, "PreToolUse", body.clone());
        hook(claude, "PostToolUse", body);
    }

    fn answer_to(claude: &mut ClaudeTerminal, event: &str, body: Value) -> Option<String> {
        let (tx, mut rx) = oneshot::channel();
        let call = HookCall {
            event: event.into(),
            body,
            reply: Some(tx),
        };
        claude.hook(call, &mut Effects::default());
        let answer = rx.try_recv().ok()?["hookSpecificOutput"].take();
        assert_eq!(answer["hookEventName"], event);
        answer["additionalContext"].as_str().map(str::to_owned)
    }

    fn call(tool: &str, id: &str) -> Value {
        json!({
            "tool_name": tool, "tool_use_id": id,
            "tool_input": { "command": "node check.js" },
            "tool_response": "ok", "error": "2 cases differ", "duration_ms": 40_000,
        })
    }

    #[test]
    fn a_slow_check_that_is_run_again_answers_with_its_total() {
        for end in ["PostToolUse", "PostToolUseFailure"] {
            let (mut claude, _dir) = mid_turn("");
            let run = |claude: &mut ClaudeTerminal| answer_to(claude, end, call("Bash", "toolu_1"));
            assert_eq!(run(&mut claude), None);
            let told = run(&mut claude).unwrap();
            assert!(
                told.contains("`check.js` has now taken 1 min 20 s"),
                "{told}"
            );
            claude
                .input(Input::Turn("go on".into()), &mut Effects::default())
                .unwrap();
            assert_eq!(run(&mut claude), None, "a new turn counts anew");
        }
    }

    #[test]
    fn a_slow_check_inside_a_script_is_told_with_the_next_result_the_model_reads() {
        let (mut claude, _dir) = mid_turn("");
        for id in ["repl_a", "repl_b"] {
            assert_eq!(
                answer_to(&mut claude, "PostToolUse", call("Bash", id)),
                None
            );
        }
        let told = answer_to(&mut claude, "PostToolUse", call("Poll", "toolu_2")).unwrap();
        assert!(told.contains("in 2 runs"), "{told}");
        assert_eq!(
            answer_to(&mut claude, "PostToolUse", call("Poll", "toolu_3")),
            None
        );
    }

    #[test]
    fn a_steer_reaches_the_model_with_the_next_result_it_reads_and_is_confirmed_then() {
        let (mut claude, _dir) = mid_turn("");
        let steer = |claude: &mut ClaudeTerminal, text: &str| {
            claude.steer(vec![], text.into(), &mut Effects::default())
        };
        steer(&mut claude, "Use blue.").unwrap();
        steer(&mut claude, "And round corners.").unwrap();
        assert_eq!(
            answer_to(&mut claude, "PostToolUse", call("Read", "repl_a")),
            None,
            "a script's own calls are not read by the model"
        );
        let (tx, mut rx) = oneshot::channel();
        let mut fx = Effects::default();
        claude.hook(
            HookCall {
                event: "PostToolUse".into(),
                body: call("Read", "toolu_1"),
                reply: Some(tx),
            },
            &mut fx,
        );
        let answer = rx.try_recv().unwrap();
        assert_eq!(
            answer["hookSpecificOutput"]["additionalContext"],
            "Use blue.\n\nAnd round corners."
        );
        for text in ["Use blue.", "And round corners."] {
            let confirmed = ConnectionOutput::InputConfirmed(text.into());
            assert!(fx.emit.contains(&confirmed), "{:?}", fx.emit);
        }
        assert_eq!(
            answer_to(&mut claude, "PostToolUse", call("Read", "toolu_2")),
            None,
            "it is told once"
        );
    }

    #[test]
    fn a_steer_too_long_for_an_answer_or_outside_a_turn_is_refused() {
        let (mut claude, _dir) = mid_turn("");
        let mut fx = Effects::default();
        assert!(matches!(
            claude.steer(vec![], "x".repeat(LONGEST_ANSWER + 1), &mut fx),
            Err(InputError::Unsupported(_))
        ));
        claude.end_turn(&mut fx);
        assert_eq!(
            claude.steer(vec![], "late".into(), &mut fx),
            Err(InputError::NotInTurn)
        );
    }

    fn report(claude: &mut ClaudeTerminal, state: Status) -> Effects {
        report_saying(claude, state, None)
    }

    fn report_saying(
        claude: &mut ClaudeTerminal,
        state: Status,
        message: Option<String>,
    ) -> Effects {
        let mut fx = Effects::default();
        claude.reported(&Reported::Status { state, message }, &mut fx);
        fx
    }

    fn running(kind: &str) -> Value {
        json!([
            { "id": "b1", "type": "shell", "status": "completed", "command": "true" },
            { "id": "b2", "type": kind, "status": "running", "command": "cargo test" },
        ])
    }

    fn ends(out: &[ConnectionOutput]) -> bool {
        out.iter()
            .any(|o| matches!(o, ConnectionOutput::TurnEnded(_)))
    }

    #[test]
    fn a_stop_with_work_running_in_the_background_waits_for_the_stop_after_it() {
        for kind in ["shell", "monitor"] {
            let (mut claude, _dir) = mid_turn("");
            if kind == "monitor" {
                monitor_started(&mut claude, false);
            }
            let out = stop_with(&mut claude, running(kind));
            assert!(!ends(&out), "{kind}: {out:?}");
            assert!(
                out.contains(&ConnectionOutput::BackgroundWork),
                "{kind}: {out:?}"
            );
            assert!(claude.waits_in_background(), "{kind}");
            let idle = report(&mut claude, Status::Idle);
            assert!(
                idle.emit.is_empty() && idle.wake_after.is_none(),
                "{kind}: {idle:?}"
            );
            report(&mut claude, Status::Working);
            assert!(!claude.waits_in_background(), "{kind}");
            let out = stop_with(&mut claude, json!([]));
            assert_eq!(
                out.last(),
                Some(&ConnectionOutput::TurnEnded(TurnEnd::Completed)),
                "{kind}"
            );
        }
    }

    #[test]
    fn a_working_state_that_names_the_running_work_keeps_the_turn_open() {
        for kind in ["shell", "monitor"] {
            let (mut claude, _dir) = mid_turn("");
            if kind == "monitor" {
                monitor_started(&mut claude, false);
            }
            let mut fx = Effects::default();
            let call = HookCall {
                event: "Stop".into(),
                body: json!({
                    "last_assistant_message": "never written",
                    "background_tasks": running(kind),
                }),
                reply: None,
            };
            claude.hook(call, &mut fx);
            let named = Some(format!("1 {kind} still running"));
            report_saying(&mut claude, Status::Working, named.clone());
            let mut out = Vec::new();
            while fx.wake_after.is_some() {
                fx = Effects::default();
                claude.wake(&mut fx);
                out.append(&mut fx.emit);
            }
            assert!(!ends(&out), "{kind}: {out:?}");
            assert!(
                out.contains(&ConnectionOutput::BackgroundWork),
                "{kind}: {out:?}"
            );
            report_saying(&mut claude, Status::Working, named);
            assert!(claude.waits_in_background(), "{kind}");

            report(&mut claude, Status::Working);
            assert!(!claude.waits_in_background(), "{kind}");
            assert!(ends(&stop_with(&mut claude, json!([]))), "{kind}");
        }
    }

    fn stop_answered(
        claude: &mut ClaudeTerminal,
        background: Value,
        asked_already: bool,
    ) -> (Option<Value>, Vec<ConnectionOutput>) {
        let (reply, mut answer) = oneshot::channel();
        let mut fx = Effects::default();
        let call = HookCall {
            event: "Stop".into(),
            body: json!({
                "last_assistant_message": "",
                "stop_hook_active": asked_already,
                "background_tasks": background,
            }),
            reply: Some(reply),
        };
        claude.hook(call, &mut fx);
        (answer.try_recv().ok(), fx.emit)
    }

    #[test]
    fn a_stop_with_a_command_still_running_asks_once_and_then_waits_for_it() {
        let (mut claude, _dir) = mid_turn("");
        let (answer, out) = stop_answered(&mut claude, running("shell"), false);
        let answer = answer.expect("the agent was not asked");
        assert_eq!(answer["decision"], "block");
        let reason = answer["reason"].as_str().unwrap();
        assert!(reason.contains("- b2: cargo test"), "{reason}");
        assert!(!reason.contains("b1"), "{reason}");
        assert!(!ends(&out), "{out:?}");
        assert!(!claude.waits_in_background());

        let (answer, out) = stop_answered(&mut claude, running("shell"), true);
        assert_eq!(answer, None);
        assert!(!ends(&out), "{out:?}");
        assert!(claude.waits_in_background());
    }

    #[test]
    fn a_stop_after_the_agent_stopped_its_server_ends_the_turn() {
        let (mut claude, _dir) = mid_turn("");
        assert!(
            stop_answered(&mut claude, running("shell"), false)
                .0
                .is_some()
        );
        let (answer, out) = stop_answered(&mut claude, json!([]), true);
        assert_eq!(answer, None);
        assert_eq!(
            out.last(),
            Some(&ConnectionOutput::TurnEnded(TurnEnd::Completed))
        );
    }

    #[test]
    fn a_stop_with_nothing_to_wait_for_or_an_interrupt_asks_nothing() {
        let (mut claude, _dir) = mid_turn("");
        let (answer, out) = stop_answered(&mut claude, json!([]), false);
        assert_eq!(answer, None);
        assert!(ends(&out), "{out:?}");

        let (mut claude, _dir) = mid_turn("");
        claude.interrupting = true;
        assert_eq!(stop_answered(&mut claude, running("shell"), false).0, None);
    }

    #[test]
    fn a_stop_with_finished_work_or_a_subagent_in_the_background_ends_the_turn() {
        let (mut claude, _dir) = mid_turn("");
        let others = json!([
            { "id": "b1", "type": "shell", "status": "completed" },
            { "id": "a1", "type": "subagent", "status": "running", "agent_type": "general-purpose" },
        ]);
        let out = stop_with(&mut claude, others);
        assert_eq!(
            out.last(),
            Some(&ConnectionOutput::TurnEnded(TurnEnd::Completed))
        );
    }

    #[test]
    fn a_stop_with_only_a_monitor_that_runs_until_the_session_ends_ends_the_turn() {
        for started in [Some(true), None] {
            let (mut claude, _dir) = mid_turn("");
            if let Some(persistent) = started {
                monitor_started(&mut claude, persistent);
            }
            let out = stop_with(&mut claude, running("monitor"));
            assert_eq!(
                out.last(),
                Some(&ConnectionOutput::TurnEnded(TurnEnd::Completed)),
                "{started:?}: {out:?}"
            );
            assert!(!claude.waits_in_background(), "{started:?}");
        }
    }

    #[test]
    fn an_interrupt_while_claude_code_waits_on_background_work_ends_the_turn_at_once() {
        let (mut claude, _dir) = mid_turn("");
        stop_with(&mut claude, running("shell"));
        let mut fx = Effects::default();
        claude.input(Input::Interrupt, &mut fx).unwrap();
        assert_eq!(
            fx.emit.last(),
            Some(&ConnectionOutput::TurnEnded(TurnEnd::Interrupted))
        );
        assert!(!claude.waits_in_background());
    }

    fn wake_scheduled(claude: &mut ClaudeTerminal, seconds: u64) {
        let body = json!({
            "tool_name": "ScheduleWakeup",
            "tool_use_id": "toolu_2",
            "tool_input": { "delaySeconds": seconds, "prompt": "check the build", "reason": "wait" },
            "tool_response": { "scheduled": true },
        });
        hook(claude, "PreToolUse", body.clone());
        hook(claude, "PostToolUse", body);
    }

    fn stop_effects(claude: &mut ClaudeTerminal) -> Effects {
        let mut fx = Effects::default();
        let body = json!({ "last_assistant_message": "", "background_tasks": [] });
        let call = HookCall {
            event: "Stop".into(),
            body,
            reply: None,
        };
        claude.hook(call, &mut fx);
        fx
    }

    fn fake_clock(claude: &mut ClaudeTerminal, start_ms: u64) -> Arc<AtomicU64> {
        let now = Arc::new(AtomicU64::new(start_ms));
        let shared = Arc::clone(&now);
        claude.set_clock(Box::new(move || {
            Duration::from_millis(shared.load(Ordering::SeqCst))
        }));
        now
    }

    #[test]
    fn a_stop_with_a_schedule_wakeup_pending_waits_until_its_time_plus_a_margin() {
        let (mut claude, _dir) = mid_turn("");
        let now = fake_clock(&mut claude, 1_000);
        wake_scheduled(&mut claude, 900);
        let stop = stop_effects(&mut claude);
        assert!(!ends(&stop.emit), "{:?}", stop.emit);
        assert!(claude.waits_in_background());
        assert_eq!(
            stop.wake_after,
            Some(Duration::from_secs(900) + WAKE_MARGIN)
        );

        let until = 901_000 + WAKE_MARGIN.as_millis() as u64;
        now.store(until - 1, Ordering::SeqCst);
        let mut early = Effects::default();
        claude.wake(&mut early);
        assert!(!ends(&early.emit), "{:?}", early.emit);
        assert!(claude.waits_in_background());
        assert_eq!(early.wake_after, Some(Duration::from_millis(1)));

        now.store(until, Ordering::SeqCst);
        let mut due = Effects::default();
        claude.wake(&mut due);
        assert_eq!(
            due.emit.last(),
            Some(&ConnectionOutput::TurnEnded(TurnEnd::Completed)),
            "{:?}",
            due.emit
        );
        assert!(!claude.waits_in_background());
    }

    #[test]
    fn a_stop_after_a_schedule_wakeup_fired_ends_the_turn_though_its_margin_has_not_passed() {
        let (mut claude, _dir) = mid_turn("");
        fake_clock(&mut claude, 1_000);
        wake_scheduled(&mut claude, 900);
        assert!(!ends(&stop_effects(&mut claude).emit));
        report(&mut claude, Status::Working);
        assert!(!claude.waits_in_background());
        let stop = stop_effects(&mut claude);
        assert_eq!(
            stop.emit.last(),
            Some(&ConnectionOutput::TurnEnded(TurnEnd::Completed)),
            "{:?}",
            stop.emit
        );
    }

    #[test]
    fn a_stop_past_the_wakeups_time_plus_its_margin_ends_the_turn_as_any_stop_does() {
        let (mut claude, _dir) = mid_turn("");
        let now = fake_clock(&mut claude, 1_000);
        wake_scheduled(&mut claude, 900);
        assert!(!ends(&stop_effects(&mut claude).emit));
        now.store(901_000 + WAKE_MARGIN.as_millis() as u64, Ordering::SeqCst);
        let stop = stop_effects(&mut claude);
        assert_eq!(
            stop.emit.last(),
            Some(&ConnectionOutput::TurnEnded(TurnEnd::Completed)),
            "{:?}",
            stop.emit
        );
    }

    #[test]
    fn a_wakeup_that_expires_while_the_last_text_is_awaited_ends_the_turn() {
        let (mut claude, _dir) = mid_turn("");
        let now = fake_clock(&mut claude, 1_000);
        wake_scheduled(&mut claude, 60);
        let until = 61_000 + WAKE_MARGIN.as_millis() as u64;
        now.store(until - 10, Ordering::SeqCst);
        let mut fx = Effects::default();
        let call = HookCall {
            event: "Stop".into(),
            body: json!({ "last_assistant_message": "never written", "background_tasks": [] }),
            reply: None,
        };
        claude.hook(call, &mut fx);
        assert!(claude.waits_in_background());
        while let Some(after) = fx.wake_after {
            now.fetch_add(after.as_millis() as u64, Ordering::SeqCst);
            fx = Effects::default();
            claude.wake(&mut fx);
        }
        assert!(ends(&fx.emit), "{:?}", fx.emit);
        assert!(!claude.waits_in_background());
    }

    #[test]
    fn a_schedule_wakeup_that_was_called_off_holds_no_turn() {
        let (mut claude, _dir) = mid_turn("");
        fake_clock(&mut claude, 1_000);
        wake_scheduled(&mut claude, 900);
        let off = json!({
            "tool_name": "ScheduleWakeup",
            "tool_use_id": "toolu_3",
            "tool_input": { "stop": true, "delaySeconds": 900 },
            "tool_response": {},
        });
        hook(&mut claude, "PreToolUse", off.clone());
        hook(&mut claude, "PostToolUse", off);
        let stop = stop_effects(&mut claude);
        assert!(ends(&stop.emit), "{:?}", stop.emit);
    }

    #[test]
    fn work_that_ends_before_a_wakeup_is_due_leaves_the_wakeup_pending() {
        let running = json!([{ "id": "b1", "type": "shell", "status": "running" }]);
        for (resumed_at, still_pending) in [(400_000, true), (901_000, false)] {
            let (mut claude, _dir) = mid_turn("");
            let now = fake_clock(&mut claude, 1_000);
            wake_scheduled(&mut claude, 900);
            assert!(!ends(&stop_with(&mut claude, running.clone())));
            now.store(resumed_at, Ordering::SeqCst);
            report(&mut claude, Status::Working);
            let stop = stop_effects(&mut claude);
            assert_eq!(!ends(&stop.emit), still_pending, "{:?}", stop.emit);
            assert_eq!(claude.waits_in_background(), still_pending);
        }
    }

    #[test]
    fn a_pending_wakeup_is_expected_to_be_silent_as_long_as_claude_code_lets_it_be() {
        for (asked, held) in [(5, 60), (900, 900), (3_600, 3_600), (90_000, 3_600)] {
            let (mut claude, _dir) = mid_turn("");
            fake_clock(&mut claude, 1_000);
            wake_scheduled(&mut claude, asked);
            assert_eq!(claude.expected_silence(), Duration::ZERO);
            let wait = Duration::from_secs(held) + WAKE_MARGIN;
            assert_eq!(stop_effects(&mut claude).wake_after, Some(wait));
            assert_eq!(claude.expected_silence(), wait);
        }
    }

    const PROMPT_ON_SCREEN: &str =
        include_str!("../../../fixtures/failures/claude-screen-prompt-mentions-limits.txt");

    #[test]
    fn a_prompt_too_long_is_its_own_failure_whatever_the_screen_says_of_limits() {
        let said = include_str!("../../../fixtures/failures/claude-prompt-too-long.txt").trim();
        for category in [None, Some("invalid_request"), Some("rate_limit")] {
            let (mut claude, _dir) = mid_turn(PROMPT_ON_SCREEN);
            let out = stop_failure(&mut claude, category, said);
            assert_eq!(
                out.last(),
                Some(&ConnectionOutput::Failed(Failure::PromptTooLong {
                    detail: said.into()
                })),
                "{category:?}"
            );
        }
    }

    #[test]
    fn only_claude_codes_own_notice_on_the_screen_is_read_as_a_limit() {
        for category in [None, Some("rate_limit"), Some("server_error")] {
            let (mut claude, _dir) = mid_turn(PROMPT_ON_SCREEN);
            let out = stop_failure(&mut claude, category, "the turn failed");
            assert!(
                !matches!(
                    out.last(),
                    Some(ConnectionOutput::Failed(Failure::Error {
                        provider: Some(ProviderFailure::UsageLimit { .. }),
                        ..
                    }))
                ),
                "{category:?}: {out:?}"
            );
        }
        let notice = "You've hit your weekly limit \u{b7} resets Nov 16, 11pm";
        let (mut claude, _dir) = mid_turn(&format!("{PROMPT_ON_SCREEN}  \u{23bf}  {notice}\n"));
        let out = stop_failure(&mut claude, Some("rate_limit"), "the turn failed");
        assert_eq!(
            out.last(),
            Some(&ConnectionOutput::Failed(Failure::Error {
                detail: "the turn failed".into(),
                provider: Some(ProviderFailure::UsageLimit {
                    said: format!("\u{23bf}  {notice}"),
                    resets_at: None,
                    backoff: None,
                }),
            }))
        );
        assert!(
            out[..out.len() - 1]
                .iter()
                .all(|o| !format!("{o:?}").contains("weekly limit")),
            "the screen writes no item: {out:?}"
        );
        let now = x100_core::time::Timestamp::from_millis(1_794_387_600_000);
        let read = limits::read_limit(&format!("\u{23bf}  {notice}"), now);
        assert_eq!(read.window.as_deref(), Some("7-day"));
        assert!(read.resets_at.is_some_and(|at| at > now), "{read:?}");
    }

    #[test]
    fn a_start_that_never_shows_the_prompt_fails_with_the_screen_it_showed() {
        let dir = tempfile::tempdir().unwrap();
        let setup = Setup {
            lease: Lease::first(x100_core::id::RunId::from_u128(1)),
            version: "2.1.322".into(),
            warnings: Vec::new(),
            session: "s".into(),
            initial_context: String::new(),
            price: crate::claude::models()[5].levels[0].1,
            window: 200_000,
            status: dir.path().join("status.json"),
            login: (LoginPlace::same(dir.path()), dir.path().join("link")),
        };
        let shown = "Do you trust the files in this folder?";
        let mut claude = ClaudeTerminal::new(setup, Screen::showing(Size::default(), shown));
        let mut fx = Effects::default();
        claude.begin(&mut fx);
        claude.wake(&mut fx);
        let Some(ConnectionOutput::Failed(Failure::Error { detail, .. })) = fx.emit.last() else {
            panic!("a failed start: {:?}", fx.emit);
        };
        assert!(detail.contains(shown), "{detail}");
        assert!(
            fx.emit
                .iter()
                .all(|o| !format!("{o:?}").contains(shown)
                    || matches!(o, ConnectionOutput::Failed(_))),
            "the screen is in the failure only: {:?}",
            fx.emit
        );
    }

    #[test]
    fn in_turn_post_compact_and_blocked_status_emit_structured_sourced_items() {
        let (mut claude, _dir) = mid_turn("");
        let mut fx = Effects::default();
        claude.hook(
            HookCall {
                event: "PostCompact".into(),
                body: json!({ "trigger": "auto", "compact_summary": "trimmed history" }),
                reply: None,
            },
            &mut fx,
        );
        claude.reported(
            &Reported::Status {
                state: Status::Blocked("prompt".into()),
                message: Some("waiting".into()),
            },
            &mut fx,
        );
        let lease = Lease::first(x100_core::id::RunId::from_u128(1));
        assert!(fx.emit.iter().any(|o| matches!(
            o,
            ConnectionOutput::Placed { source: Some(s), output, .. }
                if *s == format!("claude:s:{lease}:compact:1")
                && matches!(**output, ConnectionOutput::CompactionBoundary(ref d) if d.contains("trimmed history"))
        )));
        assert!(fx.emit.iter().any(|o| matches!(
            o,
            ConnectionOutput::Placed { source: Some(s), output, .. }
                if *s == format!("claude:s:{lease}:blocked:1:prompt")
                && matches!(**output, ConnectionOutput::Warning(ref w) if w.contains("waiting"))
        )));
    }

    #[test]
    fn a_turn_stopped_on_a_limit_is_a_usage_limit_with_its_words() {
        let dir = tempfile::tempdir().unwrap();
        let price = crate::claude::models()[5].levels[0].1;
        let setup = Setup {
            lease: Lease::first(x100_core::id::RunId::from_u128(1)),
            version: "2.1.322".into(),
            warnings: Vec::new(),
            session: "s".into(),
            initial_context: String::new(),
            price,
            window: 1_000_000,
            status: dir.path().join("status.json"),
            login: (LoginPlace::same(dir.path()), dir.path().join("link")),
        };
        let mut claude = ClaudeTerminal::new(setup, Screen::blank(Size::default()));
        let mut fx = Effects::default();
        claude.input(Input::Turn("go".into()), &mut fx).unwrap();
        let said = "You've hit your 5-hour limit \u{b7} resets 11pm";
        let stop = HookCall {
            event: "StopFailure".into(),
            body: json!({ "error": "rate_limit", "last_assistant_message": said }),
            reply: None,
        };
        claude.hook(stop, &mut fx);
        assert_eq!(
            fx.emit.last(),
            Some(&ConnectionOutput::Failed(Failure::Error {
                detail: said.into(),
                provider: Some(ProviderFailure::UsageLimit {
                    said: said.into(),
                    resets_at: None,
                    backoff: None,
                }),
            }))
        );
    }
}
