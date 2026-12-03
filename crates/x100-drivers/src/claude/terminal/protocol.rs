//! Driving Claude Code's own terminal program: turns are typed, and what it does is heard from its
//! hooks, its session file and the state it reports on its terminal.
//!
//! - Ready: the program has reported `idle` on its terminal, so the prompt box takes input.
//!   (`SessionStart` is not sent to `http` hooks; every other hook names the session file.)
//! - A turn: its input pasted, then Enter as a separate write. Tool calls and results come from
//!   `PreToolUse`, `PostToolUse` and `PostToolUseFailure`, text from the session file.
//! - Its end: `Stop`, once the session file holds the last message the hook names (Claude Code
//!   writes the file a moment after), or `StopFailure` with an error category. An interrupted turn fires neither,
//!   so it ends when the terminal reports the program idle again. If a hook never comes, the
//!   terminal's report ends the turn a little later, with a warning.
//! - Usage: each request's tokens in the session file, at the model's listed price.
//! - Subagents: what they do is read from their own files ([`super::children`]) and never counts
//!   as the turn's. A hook that a subagent caused says so with `agent_id`: its tool calls are
//!   read from its file instead, and its `StopFailure` is its own, not the turn's.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::oneshot;
use x100_core::capacity::UsageWindow;
use x100_core::driver::{ContextFill, Failure};
use x100_core::harness::ProviderFailure;
use x100_core::ledger::CostBasis;
use x100_core::money::{Money, Price, Usage};
use x100_core::transcript::SubEnd;

use super::children::Children;
use super::transcript::Transcript;
use crate::claude::rows::Said;
use crate::failure::{classify_claude, is_prompt_too_long};
use crate::handle::InputError;
use crate::harness::LoginPlace;
use crate::limits::{self, looks_like_usage_limit, window_name};
use crate::output::{Decision, DriverOutput, PermissionId, PermissionRequest, Spent, TurnEnd};
use crate::protocol::{Effects, HookCall, Input, Key, Protocol, Ready};
use crate::terminal::pty::Screen;
use crate::terminal::{Reported, Status};

/// How long the program has to show its prompt box once started.
const START_LIMIT: Duration = Duration::from_secs(60);
/// How long a hook may lag the terminal's report that a turn is over before the report is taken.
const HOOK_GRACE: Duration = Duration::from_secs(5);
/// Claude Code tells a paste from typing by timing, so Enter follows the paste after this.
const ENTER_AFTER_PASTE: Duration = Duration::from_millis(250);
/// How often, and how many times, the session file is read for a turn's last message after `Stop`.
const ROWS_EVERY: Duration = Duration::from_millis(50);
const ROWS_TRIES: u32 = 100;
/// How often a subagent's file is read for what it has written, while any has not finished.
const CHILD_EVERY: Duration = Duration::from_millis(250);
/// A typed slash command opens a menu; Enter is sent once it is drawn.
const ENTER_AFTER_COMMAND: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Turn,
    Compaction,
}

/// What a wake is for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Waiting {
    Start,
    /// The terminal said turn `turn` is over; the hook that says so has not come yet.
    Hook {
        turn: u64,
        error: Option<String>,
    },
    /// `Stop` came; the session file does not yet hold the message it names.
    Rows {
        want: String,
        tries: u32,
    },
    /// A subagent has not finished: its file is read again.
    Children,
}

/// What a driver's protocol is started with.
pub(crate) struct Setup {
    pub version: String,
    pub warnings: Vec<String>,
    pub session: String,
    pub initial_context: String,
    pub price: Price,
    pub window: u64,
    /// Where the status line command records Claude Code's status.
    pub status: PathBuf,
    /// Where the driver's login is, and the link in its home through which Claude Code reaches
    /// it, so the session file Claude Code names is read where it is on this side.
    pub login: (LoginPlace, PathBuf),
}

pub(crate) struct ClaudeTerminal {
    setup: Setup,
    pending_initial: Option<String>,
    screen: Screen,
    idle: bool,
    ready: bool,
    phase: Option<Phase>,
    turn: u64,
    interrupting: bool,
    waiting: Option<Waiting>,
    transcript: Option<Transcript>,
    children: Children,
    last_text: Option<String>,
    asked: HashMap<String, oneshot::Sender<Value>>,
    next_ask: u64,
}

impl ClaudeTerminal {
    pub(crate) fn new(setup: Setup, screen: Screen) -> Self {
        let pending_initial =
            (!setup.initial_context.is_empty()).then(|| setup.initial_context.clone());
        Self {
            setup,
            pending_initial,
            screen,
            idle: false,
            ready: false,
            phase: None,
            turn: 0,
            interrupting: false,
            waiting: None,
            transcript: None,
            children: Children::new(),
            last_text: None,
            asked: HashMap::new(),
            next_ask: 0,
        }
    }

    /// Subagents are timed by `now`, which a test moves by hand.
    #[cfg(test)]
    pub(super) fn set_clock(&mut self, now: Box<dyn Fn() -> Duration + Send>) {
        self.children = Children::with_clock(now);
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
        fx.started = Some(Ok(Ready {
            version: self.setup.version.clone(),
            warnings: std::mem::take(&mut self.setup.warnings),
            session: Some(self.setup.session.clone()),
        }));
    }

    /// Emits the text and the shown thinking written to the session file since it was last read.
    /// Only the model's text is what a turn's last message is checked against: its thinking is
    /// not an answer.
    fn read_text(&mut self, fx: &mut Effects) {
        let Some(transcript) = &mut self.transcript else {
            return;
        };
        for block in transcript.read().blocks {
            let output = match block.said {
                Said::Text(text) => {
                    self.last_text = Some(text.clone());
                    DriverOutput::Text(text)
                }
                Said::Thinking(text) => DriverOutput::Thinking(text),
                _ => continue,
            };
            fx.emit(output.placed(None, block.source));
        }
    }

    /// Emits what the subagents' files have gained.
    fn read_children(&mut self, fx: &mut Effects) {
        for output in self.children.poll() {
            fx.emit(output);
        }
    }

    /// Reads the subagents again soon, while any has not finished, unless something else is
    /// already waited for: those waits read them when they end.
    fn watch_children(&mut self, fx: &mut Effects) {
        if self.waiting.is_none() && self.children.active() {
            self.wait(Waiting::Children, CHILD_EVERY, fx);
        }
    }

    /// What the requests since the last end cost, one charge for each, and how full the last one
    /// left the context. A request is charged under an id of its own: a session resumed by
    /// another driver is read from its top, and the requests it holds were charged already.
    fn spent(&mut self, fx: &mut Effects) -> Option<ContextFill> {
        self.read_text(fx);
        let requests = self
            .transcript
            .as_mut()
            .map(Transcript::take_requests)
            .unwrap_or_default();
        if requests.is_empty() {
            // Nothing was written to charge, which a compaction's summary request is.
            fx.emit(DriverOutput::Spent(Spent {
                usage: Usage::default(),
                cost: Money::ZERO,
                basis: CostBasis::Listed,
            }));
            return None;
        }
        for (id, usage) in &requests {
            let source = self.transcript.as_ref().map(|t| t.charge_source(id));
            let spent = Spent {
                usage: *usage,
                cost: self.setup.price.cost(usage),
                basis: CostBasis::Listed,
            };
            fx.emit(DriverOutput::Spent(spent).placed(None, source));
        }
        requests.last().map(|(_, r)| ContextFill {
            used: r.all_input() + r.output,
            window: self.setup.window,
        })
    }

    /// Passes on the login's usage windows from what the status line last recorded, at every
    /// turn's end, so the daemon hears them even unchanged and records when it last did. Claude
    /// Code runs its status line only now and then, so the record may be a turn old.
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
            fx.emit(DriverOutput::Usage(windows));
        }
    }

    fn end_turn(&mut self, fx: &mut Effects) {
        self.report_windows(fx);
        let interrupted = std::mem::take(&mut self.interrupting);
        self.phase = None;
        self.waiting = None;
        if let Some(context) = self.spent(fx) {
            fx.emit(DriverOutput::Context(context));
        }
        fx.emit(DriverOutput::TurnEnded(if interrupted {
            TurnEnd::Interrupted
        } else {
            TurnEnd::Completed
        }));
    }

    /// Ends the turn once the session file holds `want`, its last message, reading it again
    /// shortly if it does not yet.
    fn end_when_written(&mut self, want: String, tries: u32, fx: &mut Effects) {
        self.read_text(fx);
        let written =
            want.is_empty() || self.last_text.as_deref().is_some_and(|t| t.trim() == want);
        if written || tries >= ROWS_TRIES {
            if !written {
                fx.emit(DriverOutput::Warning(
                    "Claude Code's session file did not show the turn's last message; its usage \
                     may be short"
                        .into(),
                ));
            }
            self.end_turn(fx);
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

    fn fail(&mut self, failure: Failure, fx: &mut Effects) {
        self.phase = None;
        self.waiting = None;
        self.spent(fx);
        fx.emit(DriverOutput::Failed(failure));
    }

    /// What a failed turn was. A prompt longer than the model's window is the run's own problem
    /// and is told first: the prompt's text, which is on the screen, may well mention limits.
    fn failure(&self, category: Option<&str>, detail: String) -> Failure {
        if is_prompt_too_long(&detail) {
            return Failure::PromptTooLong { detail };
        }
        let provider = self.classify(category, &detail);
        Failure::Error { detail, provider }
    }

    /// A failed turn's usage limit, read from what the program said or showed before its
    /// category: a subscription's limit may come with the category `rate_limit` or with none,
    /// and it is not a rate limit to cool off from but a window spent until it resets. Its words
    /// say when; [`crate::limits::read_limit`] reads them where the clock is. The screen is read
    /// only for a failure of no other category, and only for a line that begins as Claude Code's
    /// own notice does: the screen also shows the prompt, the model's text and tools' output.
    fn classify(&self, category: Option<&str>, detail: &str) -> Option<ProviderFailure> {
        let screen = self.screen.text();
        let said = if looks_like_usage_limit(detail) {
            Some(detail.trim().to_owned())
        } else if category.is_none_or(|c| c == "rate_limit") {
            screen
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

impl Protocol for ClaudeTerminal {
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
        // A hook a subagent caused says whose it is. What it does is read from its file, and how
        // it stops is its own: neither belongs to the driver's turn.
        let child = body["agent_id"].as_str().filter(|a| !a.is_empty());
        match (call.event.as_str(), child) {
            ("PreToolUse" | "PostToolUse" | "PostToolUseFailure", Some(_)) => {
                self.read_children(fx);
                self.watch_children(fx);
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
                self.watch_children(fx);
                return;
            }
            ("SubagentStart", _) => {
                if let Some(agent) = body["agent_id"].as_str() {
                    self.children.started(agent, body["agent_type"].as_str());
                }
                self.read_children(fx);
                self.watch_children(fx);
                return;
            }
            ("SubagentStop", _) => {
                if let Some(agent) = body["agent_id"].as_str() {
                    self.children
                        .stopped(agent, SubEnd::Completed { summary: None });
                }
                self.read_children(fx);
                self.watch_children(fx);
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
                fx.emit(DriverOutput::ToolCall {
                    id: call_id.to_owned(),
                    name: tool.to_owned(),
                    input: body["tool_input"].clone(),
                });
            }
            "PostToolUse" | "PostToolUseFailure" => {
                let is_error = call.event == "PostToolUseFailure";
                let output = if is_error {
                    Self::tool_output(&body["error"])
                } else {
                    self.children.spawned(call_id, tool, &body["tool_response"]);
                    Self::tool_output(&body["tool_response"])
                };
                fx.emit(DriverOutput::ToolResult {
                    id: call_id.to_owned(),
                    output,
                    is_error,
                });
                self.read_children(fx);
                self.watch_children(fx);
            }
            "PermissionRequest" => {
                let Some(reply) = call.reply else { return };
                self.next_ask += 1;
                let id = format!("hook-{}", self.next_ask);
                self.asked.insert(id.clone(), reply);
                fx.emit(DriverOutput::PermissionRequest(PermissionRequest {
                    id: PermissionId(id),
                    tool: body["tool_name"].as_str().unwrap_or_default().to_owned(),
                    input: body["tool_input"].clone(),
                }));
            }
            "Stop" if self.phase == Some(Phase::Turn) => {
                let want = body["last_assistant_message"]
                    .as_str()
                    .unwrap_or_default()
                    .trim()
                    .to_owned();
                self.end_when_written(want, 0, fx);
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
                // The summary's request is not in the session file, and the context it leaves is
                // known only once the next request is made.
                self.spent(fx);
                fx.emit(DriverOutput::Compacted);
            }
            _ => {}
        }
        self.watch_children(fx);
    }

    fn reported(&mut self, report: &Reported, fx: &mut Effects) {
        let Reported::Status { state, message } = report else {
            return;
        };
        match state {
            Status::Idle | Status::Done => {
                self.idle = true;
                self.maybe_ready(fx);
                // After `Stop`, the turn is already ending.
                let ending = matches!(self.waiting, Some(Waiting::Rows { .. }));
                if self.phase != Some(Phase::Turn) || ending {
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
                // Nobody will log in at this terminal: the login is refused or has expired.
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
            Status::Blocked(kind) => fx.emit(DriverOutput::Warning(format!(
                "Claude Code is waiting on its terminal for a {kind}: {}",
                message.as_deref().unwrap_or_default()
            ))),
            Status::Working => self.idle = false,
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
                fx.emit(DriverOutput::Failed(self.failure(None, detail)));
            }
            Some(Waiting::Rows { want, tries }) if self.phase == Some(Phase::Turn) => {
                self.end_when_written(want, tries, fx);
            }
            Some(Waiting::Hook { turn, error }) if turn == self.turn && self.phase.is_some() => {
                match error {
                    None => {
                        fx.emit(DriverOutput::Warning(
                            "Claude Code's Stop hook did not come; the turn was ended when its \
                             terminal reported it done"
                                .into(),
                        ));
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
        // Whatever ended the wait, the subagents are read again, and watched while any goes on.
        self.read_children(fx);
        self.watch_children(fx);
    }

    fn input(&mut self, input: Input, fx: &mut Effects) -> Result<(), InputError> {
        match input {
            Input::Turn(text) => {
                self.phase = Some(Phase::Turn);
                self.turn += 1;
                self.idle = false;
                let text = match self.pending_initial.take() {
                    Some(init) => format!("{init}\n\n---\n\n{text}"),
                    None => text,
                };
                // An escape inside the text could end the paste early and be read as keys.
                let text = text.replace('\x1b', "");
                let mut paste = b"\x1b[200~".to_vec();
                paste.extend_from_slice(text.as_bytes());
                paste.extend_from_slice(b"\x1b[201~");
                fx.keys.extend([
                    Key::Bytes(paste),
                    Key::Pause(ENTER_AFTER_PASTE),
                    Key::Bytes(b"\r".to_vec()),
                ]);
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
    use super::*;
    use crate::terminal::Size;

    #[test]
    fn the_windows_are_passed_on_at_every_turn_end() {
        let dir = tempfile::tempdir().unwrap();
        let status = dir.path().join("status.json");
        let price = crate::claude::models()[3].levels[0].1;
        let setup = Setup {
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
            // The shape a Max login reported on 2026-11-12.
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
                Some(&DriverOutput::TurnEnded(TurnEnd::Completed))
            );
            fx.emit
                .into_iter()
                .filter_map(|o| match o {
                    DriverOutput::Usage(w) => Some(w),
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

    /// A terminal driver mid-turn whose screen shows `screen`.
    fn mid_turn(screen: &str) -> (ClaudeTerminal, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let price = crate::claude::models()[3].levels[0].1;
        let setup = Setup {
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

    fn stop_failure(claude: &mut ClaudeTerminal, error: Option<&str>, said: &str) -> DriverOutput {
        let mut fx = Effects::default();
        let stop = HookCall {
            event: "StopFailure".into(),
            body: json!({ "error": error, "last_assistant_message": said }),
            reply: None,
        };
        claude.hook(stop, &mut fx);
        fx.emit.last().cloned().expect("an output")
    }

    /// Lines of x100's own typed prompt that talk about usage limits and resets, as the App
    /// worker's inbox did when Claude Code refused its prompt on 2026-11-30.
    const PROMPT_ON_SCREEN: &str =
        include_str!("../../../fixtures/failures/claude-screen-prompt-mentions-limits.txt");

    #[test]
    fn a_prompt_too_long_is_its_own_failure_whatever_the_screen_says_of_limits() {
        let said = include_str!("../../../fixtures/failures/claude-prompt-too-long.txt").trim();
        for category in [None, Some("invalid_request"), Some("rate_limit")] {
            let (mut claude, _dir) = mid_turn(PROMPT_ON_SCREEN);
            assert_eq!(
                stop_failure(&mut claude, category, said),
                DriverOutput::Failed(Failure::PromptTooLong {
                    detail: said.into()
                }),
                "{category:?}"
            );
        }
    }

    #[test]
    fn only_claude_codes_own_notice_on_the_screen_is_read_as_a_limit() {
        // The prompt's own words about limits are no limit, and a failure of another category
        // never reads the screen.
        for category in [None, Some("rate_limit"), Some("server_error")] {
            let (mut claude, _dir) = mid_turn(PROMPT_ON_SCREEN);
            let out = stop_failure(&mut claude, category, "the turn failed");
            assert!(
                !matches!(
                    out,
                    DriverOutput::Failed(Failure::Error {
                        provider: Some(ProviderFailure::UsageLimit { .. }),
                        ..
                    })
                ),
                "{category:?}: {out:?}"
            );
        }
        let notice = "You've hit your weekly limit \u{b7} resets Nov 16, 11pm";
        let (mut claude, _dir) = mid_turn(&format!("{PROMPT_ON_SCREEN}  \u{23bf}  {notice}\n"));
        assert_eq!(
            stop_failure(&mut claude, Some("rate_limit"), "the turn failed"),
            DriverOutput::Failed(Failure::Error {
                detail: "the turn failed".into(),
                provider: Some(ProviderFailure::UsageLimit {
                    said: format!("\u{23bf}  {notice}"),
                    resets_at: None,
                    backoff: None,
                }),
            })
        );
    }

    #[test]
    fn a_turn_stopped_on_a_limit_is_a_usage_limit_with_its_words() {
        let dir = tempfile::tempdir().unwrap();
        let price = crate::claude::models()[3].levels[0].1;
        let setup = Setup {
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
            Some(&DriverOutput::Failed(Failure::Error {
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
