use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};
use x100_core::id::RunId;
use x100_core::run::Lease;

use super::protocol::{ClaudeTerminal, Setup};
use crate::harness::LoginPlace;
use crate::output::ConnectionOutput;
use crate::protocol::{Effects, HookCall, Input, Protocol};
use crate::terminal::pty::Screen;
use crate::terminal::{Reported, Size, Status};

struct Session {
    claude: ClaudeTerminal,
    login: tempfile::TempDir,
    rows: u32,
    wakes_in: Option<Duration>,
    out: Vec<String>,
    raw: Vec<ConnectionOutput>,
}

impl Session {
    fn new() -> Self {
        let login = tempfile::tempdir().unwrap();
        let setup = Setup {
            lease: Lease::first(RunId::from_u128(1)),
            version: "2.1.333".into(),
            warnings: Vec::new(),
            session: "s".into(),
            initial_context: String::new(),
            price: crate::claude::models()[3].levels[0].1,
            window: 200_000,
            status: login.path().join("status.json"),
            login: (LoginPlace::same(login.path()), login.path().join("link")),
        };
        std::fs::write(login.path().join("s.jsonl"), "").unwrap();
        let mut session = Self {
            claude: ClaudeTerminal::new(setup, Screen::blank(Size::default())),
            login,
            rows: 0,
            wakes_in: None,
            out: Vec::new(),
            raw: Vec::new(),
        };
        session.act(|claude, fx| claude.begin(fx));
        let prompt = Reported::Status {
            state: Status::Idle,
            message: None,
        };
        session.act(|claude, fx| claude.reported(&prompt, fx));
        session.act(|claude, fx| claude.input(Input::Turn("go".into()), fx).unwrap());
        session
    }

    fn file(&self) -> PathBuf {
        self.login.path().join("s.jsonl")
    }

    fn act(&mut self, act: impl FnOnce(&mut ClaudeTerminal, &mut Effects)) {
        let mut fx = Effects::default();
        act(&mut self.claude, &mut fx);
        self.wakes_in = fx.wake_after.or(self.wakes_in);
        self.out.extend(fx.emit.iter().filter_map(shown));
        self.raw.extend(fx.emit);
    }

    fn writes(&mut self, block: Value) {
        self.rows += 1;
        let row = json!({
            "type": "assistant",
            "uuid": format!("u{}", self.rows),
            "message": { "id": "m", "content": [block] },
        });
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(self.file())
            .unwrap();
        writeln!(file, "{row}").unwrap();
    }

    fn says(&mut self, text: &str) {
        self.writes(json!({ "type": "text", "text": text }));
    }

    fn calls(&mut self, id: &str) {
        self.writes(json!({ "type": "tool_use", "id": id, "name": "Bash", "input": {} }));
    }

    fn hook(&mut self, event: &str, id: &str) {
        self.hook_of(event, "Bash", id, json!("ok"));
    }

    fn hook_of(&mut self, event: &str, tool: &str, id: &str, response: Value) {
        let body = json!({
            "transcript_path": self.file(),
            "tool_name": tool,
            "tool_use_id": id,
            "tool_input": {},
            "tool_response": response,
            "error": response,
            "last_assistant_message": "",
        });
        let call = HookCall {
            event: event.into(),
            body,
            reply: None,
        };
        self.act(|claude, fx| claude.hook(call, fx));
    }

    fn results(&self) -> Vec<(String, String, bool)> {
        self.raw
            .iter()
            .filter_map(|o| match unplaced(o) {
                ConnectionOutput::ToolResult {
                    id,
                    output,
                    is_error,
                } => Some((id.clone(), output.clone(), *is_error)),
                _ => None,
            })
            .collect()
    }

    fn waits(&mut self, polls: u32) {
        for _ in 0..polls {
            assert_eq!(self.wakes_in.take(), Some(Duration::from_millis(50)));
            self.act(|claude, fx| claude.wake(fx));
        }
    }
}

fn unplaced(out: &ConnectionOutput) -> &ConnectionOutput {
    match out {
        ConnectionOutput::Placed { output, .. } => output,
        other => other,
    }
}

fn shown(out: &ConnectionOutput) -> Option<String> {
    let ConnectionOutput::Placed { output, .. } = out else {
        return matches!(out, ConnectionOutput::TurnEnded(_)).then(|| "end".to_owned());
    };
    match &**output {
        ConnectionOutput::Text(text) => Some(text.clone()),
        ConnectionOutput::ToolCall { id, .. } => Some(format!("call {id}")),
        ConnectionOutput::ToolResult { id, .. } => Some(format!("result {id}")),
        _ => None,
    }
}

#[test]
fn text_the_session_file_shows_after_its_calls_hook_still_stands_before_the_call() {
    let mut s = Session::new();
    assert!(s.claude.settled());
    s.hook("PreToolUse", "a");
    s.says("The footer is blue.");
    s.waits(1);
    assert!(!s.claude.settled(), "the file does not show the call yet");
    s.calls("a");
    s.waits(1);
    assert!(s.claude.settled());
    s.hook("PostToolUse", "a");
    s.says("Anything else?");
    s.hook("Stop", "");
    assert_eq!(
        s.out,
        [
            "The footer is blue.",
            "call a",
            "result a",
            "Anything else?",
            "end"
        ]
    );
}

#[test]
fn calls_made_together_stand_where_the_session_file_has_them() {
    let mut s = Session::new();
    s.says("Two looks.");
    s.calls("a");
    s.hook("PreToolUse", "a");
    s.hook("PreToolUse", "b");
    s.hook("PostToolUse", "a");
    s.calls("b");
    s.hook("PostToolUse", "b");
    assert_eq!(
        s.out,
        ["Two looks.", "call a", "call b", "result a", "result b"]
    );
}

#[test]
fn a_call_the_session_file_never_shows_is_shown_after_a_bounded_wait() {
    let mut s = Session::new();
    s.hook("PreToolUse", "a");
    s.waits(99);
    assert!(s.out.is_empty(), "{:?}", s.out);
    s.waits(1);
    assert_eq!(s.out, ["call a"]);
}

#[test]
fn a_turn_that_ends_or_fails_shows_the_calls_it_still_held() {
    for (event, last) in [("Stop", Some("end")), ("StopFailure", None)] {
        let mut s = Session::new();
        s.hook("PreToolUse", "a");
        s.says("Looking.");
        s.hook(event, "");
        let want: Vec<&str> = ["Looking.", "call a"].into_iter().chain(last).collect();
        assert_eq!(s.out, want, "{event}");
    }
}

#[test]
fn what_the_session_file_has_when_a_connection_is_stopped_is_read() {
    let mut s = Session::new();
    s.hook("PreToolUse", "a");
    s.calls("a");
    s.hook("PostToolUse", "a");
    s.says("The footer is blue.");
    s.act(|claude, fx| claude.closing(fx));
    assert_eq!(s.out, ["call a", "result a", "The footer is blue."]);
}

#[test]
fn calls_a_script_makes_are_shown_at_once_though_the_session_file_never_names_them() {
    let mut s = Session::new();
    s.calls("toolu_1");
    s.hook_of("PreToolUse", "REPL", "toolu_1", json!({}));
    s.hook("PreToolUse", "repl_a");
    s.hook("PostToolUse", "repl_a");
    assert_eq!(s.out, ["call toolu_1", "call repl_a", "result repl_a"]);
    assert!(s.claude.settled());
}

#[test]
fn a_scripts_calls_stand_inside_its_own_call_and_result_whatever_order_they_finish_in() {
    let mut s = Session::new();
    s.calls("toolu_1");
    s.hook_of("PreToolUse", "REPL", "toolu_1", json!({}));
    s.hook("PreToolUse", "repl_a");
    s.hook("PreToolUse", "repl_b");
    s.hook("PostToolUse", "repl_b");
    s.hook("PostToolUse", "repl_a");
    s.hook_of(
        "PostToolUse",
        "REPL",
        "toolu_1",
        json!({ "result": "done" }),
    );
    s.hook("Stop", "");
    assert_eq!(
        s.out,
        [
            "call toolu_1",
            "call repl_a",
            "call repl_b",
            "result repl_b",
            "result repl_a",
            "result toolu_1",
            "end"
        ]
    );
}

#[test]
fn a_scripts_call_waits_behind_the_script_while_the_session_file_does_not_show_it_yet() {
    let mut s = Session::new();
    s.hook_of("PreToolUse", "REPL", "toolu_1", json!({}));
    s.hook("PreToolUse", "repl_a");
    assert!(s.out.is_empty(), "{:?}", s.out);
    s.calls("toolu_1");
    s.waits(1);
    assert_eq!(s.out, ["call toolu_1", "call repl_a"]);
}

#[test]
fn a_scripts_result_is_what_it_returned_and_never_its_code_or_the_dispatch_note() {
    let mut s = Session::new();
    s.calls("toolu_1");
    s.hook_of("PreToolUse", "REPL", "toolu_1", json!({}));
    let response = json!({
        "code": "await $`echo é`.text() // 脚本 \u{202e}",
        "result": "é",
        "stdout": "out",
        "stderr": "",
        "toolsUsed": ["Bash"],
    });
    s.hook_of("PostToolUse", "REPL", "toolu_1", response);
    assert_eq!(
        s.results(),
        [("toolu_1".to_owned(), "é\nout".to_owned(), false)]
    );
}

#[test]
fn a_script_that_throws_partway_ends_with_an_error_and_leaves_its_unfinished_calls_without_results()
{
    let mut s = Session::new();
    s.calls("toolu_1");
    s.hook_of("PreToolUse", "REPL", "toolu_1", json!({}));
    s.hook("PreToolUse", "repl_a");
    s.hook("PreToolUse", "repl_b");
    s.hook("PostToolUse", "repl_a");
    s.hook_of(
        "PostToolUseFailure",
        "REPL",
        "toolu_1",
        json!("ReferenceError: nope is not defined"),
    );
    s.hook("Stop", "");
    assert_eq!(
        s.results(),
        [
            ("repl_a".to_owned(), "ok".to_owned(), false),
            (
                "toolu_1".to_owned(),
                "ReferenceError: nope is not defined".to_owned(),
                true
            ),
        ]
    );
    assert_eq!(s.out.last().map(String::as_str), Some("end"));
    assert!(s.claude.settled());
}

#[test]
fn a_script_with_a_very_long_non_latin_body_is_shown_whole_up_to_the_bound_and_never_split_in_a_character()
 {
    let mut s = Session::new();
    s.calls("toolu_1");
    let code = "脚本é".repeat(x100_core::thread::MAX_TOOL_RESULT_BYTES);
    let body = json!({
        "transcript_path": s.file(),
        "tool_name": "REPL",
        "tool_use_id": "toolu_1",
        "tool_input": { "code": code, "description": "long" },
    });
    let call = HookCall {
        event: "PreToolUse".into(),
        body,
        reply: None,
    };
    s.act(|claude, fx| claude.hook(call, fx));
    let shown = s
        .raw
        .iter()
        .find_map(|o| match unplaced(o) {
            ConnectionOutput::ToolCall { input, .. } => Some(input.clone()),
            _ => None,
        })
        .expect("the call is shown");
    let code = shown["code"].as_str().unwrap();
    assert!(code.starts_with("脚本é脚本é"));
    assert!(
        code.len() < x100_core::thread::MAX_TOOL_RESULT_BYTES + 64,
        "{}",
        code.len()
    );
    assert_eq!(shown["description"], "long");
}

#[test]
fn a_permission_asked_for_a_scripts_call_reaches_the_daemon_at_once() {
    let mut s = Session::new();
    s.calls("toolu_1");
    s.hook_of("PreToolUse", "REPL", "toolu_1", json!({}));
    s.hook("PreToolUse", "repl_a");
    let (reply, _answer) = tokio::sync::oneshot::channel();
    let ask = HookCall {
        event: "PermissionRequest".into(),
        body: json!({ "tool_name": "Bash", "tool_input": { "command": "rm x" } }),
        reply: Some(reply),
    };
    s.act(|claude, fx| claude.hook(ask, fx));
    assert!(
        s.raw
            .iter()
            .any(|o| matches!(unplaced(o), ConnectionOutput::PermissionRequest(_))),
        "{:?}",
        s.out
    );
    assert_eq!(s.out, ["call toolu_1", "call repl_a"]);
}

#[test]
fn a_denied_script_call_is_a_failed_result_of_its_own_and_the_script_goes_on() {
    let mut s = Session::new();
    s.calls("toolu_1");
    s.hook_of("PreToolUse", "REPL", "toolu_1", json!({}));
    s.hook("PreToolUse", "repl_a");
    s.hook_of(
        "PostToolUseFailure",
        "Bash",
        "repl_a",
        json!("denied by x100"),
    );
    s.hook("PreToolUse", "repl_b");
    s.hook("PostToolUse", "repl_b");
    s.hook_of(
        "PostToolUse",
        "REPL",
        "toolu_1",
        json!({ "result": "partial" }),
    );
    assert_eq!(
        s.results(),
        [
            ("repl_a".to_owned(), "denied by x100".to_owned(), true),
            ("repl_b".to_owned(), "ok".to_owned(), false),
            ("toolu_1".to_owned(), "partial".to_owned(), false),
        ]
    );
}

#[test]
fn a_hookless_search_a_script_makes_shows_nothing_and_holds_nothing() {
    let mut s = Session::new();
    s.calls("toolu_1");
    s.hook_of("PreToolUse", "REPL", "toolu_1", json!({}));
    s.writes(json!({ "type": "tool_use", "id": "repl_s", "name": "searchTools", "input": {} }));
    s.hook_of(
        "PostToolUse",
        "REPL",
        "toolu_1",
        json!({ "result": "found" }),
    );
    assert_eq!(s.out, ["call toolu_1", "result toolu_1"]);
    assert!(s.claude.settled());
}
