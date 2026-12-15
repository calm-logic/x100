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
        let body = json!({
            "transcript_path": self.file(),
            "tool_name": "Bash",
            "tool_use_id": id,
            "tool_input": {},
            "tool_response": "ok",
            "last_assistant_message": "",
        });
        let call = HookCall {
            event: event.into(),
            body,
            reply: None,
        };
        self.act(|claude, fx| claude.hook(call, fx));
    }

    fn waits(&mut self, polls: u32) {
        for _ in 0..polls {
            assert_eq!(self.wakes_in.take(), Some(Duration::from_millis(50)));
            self.act(|claude, fx| claude.wake(fx));
        }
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
