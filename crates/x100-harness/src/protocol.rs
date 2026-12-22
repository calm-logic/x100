use std::time::Duration;

use serde_json::Value;
use tokio::sync::oneshot;
use x100_core::id::InboxItemId;
use x100_core::tool::ToolCall;

use crate::handle::InputError;
use crate::output::{ConnectionOutput, Decision, PermissionId};
use crate::terminal::Reported;

pub(crate) fn turn_text(initial: &mut Option<String>, delivery: String) -> String {
    match initial.take() {
        Some(context) => format!(
            "Initial context from x100 (background only)\n{}\n\nCurrent input\n{delivery}",
            context.trim()
        ),
        None => delivery,
    }
}

#[derive(Debug, Clone)]
pub(crate) enum Input {
    Turn(String),
    Answer(PermissionId, Decision),
    Interrupt,
    Compact,
}

#[derive(Debug, Clone)]
pub(crate) struct Ready {
    pub version: String,
    pub warnings: Vec<String>,
    pub session: Option<String>,
}

#[derive(Debug)]
pub(crate) struct HookCall {
    pub event: String,
    pub body: Value,
    pub reply: Option<oneshot::Sender<Value>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Key {
    Bytes(Vec<u8>),
    Pause(Duration),
}

#[derive(Debug, Default)]
pub(crate) struct Effects {
    pub emit: Vec<ConnectionOutput>,
    pub send: Vec<String>,
    pub started: Option<Result<Ready, String>>,
    pub daemon_calls: Vec<(String, ToolCall)>,
    pub keys: Vec<Key>,
    pub wake_after: Option<Duration>,
}

impl Effects {
    pub fn emit(&mut self, out: ConnectionOutput) {
        self.emit.push(out);
    }

    pub fn send(&mut self, line: impl Into<String>) {
        self.send.push(line.into());
    }

    pub fn send_json(&mut self, value: &serde_json::Value) {
        self.send.push(value.to_string());
    }
}

pub(crate) trait Protocol: Send + 'static {
    fn begin(&mut self, fx: &mut Effects);
    fn line(&mut self, line: &str, fx: &mut Effects);
    fn input(&mut self, input: Input, fx: &mut Effects) -> Result<(), InputError>;
    fn steer(
        &mut self,
        _items: Vec<InboxItemId>,
        _text: String,
        _fx: &mut Effects,
    ) -> Result<(), InputError> {
        Err(InputError::Unsupported("steer a running turn"))
    }
    fn daemon_reply(&mut self, _id: String, _reply: Result<String, String>, _fx: &mut Effects) {}
    fn hook(&mut self, _call: HookCall, _fx: &mut Effects) {}
    fn reported(&mut self, _report: &Reported, _fx: &mut Effects) {}
    fn wake(&mut self, _fx: &mut Effects) {}
    fn settled(&self) -> bool {
        true
    }
    fn waits_in_background(&self) -> bool {
        false
    }
    fn expected_silence(&self) -> Duration {
        Duration::ZERO
    }
    fn closing(&mut self, _fx: &mut Effects) {}
}
