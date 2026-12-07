use std::collections::HashMap;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::action::{ActionEvent, Request, Risk};
use crate::comment::Line;
use crate::effort::Effort;
use crate::event::Seq;
use crate::id::{
    ActionId, AgentId, CommentId, DriverId, EvidenceId, FileId, HarnessId, InboxItemId, MessageId,
    RunId, TaskId,
};
use crate::message::{Question, Route};
use crate::money::{Percent, Usage};
use crate::task::{Outcome, Verdict};
use crate::time::Timestamp;

pub const UNATTRIBUTED_PREFIX: &str = "agent:";

pub const MAX_TOOL_RESULT_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Pos(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadKind {
    Lead,
    Run,
    Task,
    Spec,
}

impl ThreadKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ThreadKind::Lead => "lead",
            ThreadKind::Run => "run",
            ThreadKind::Task => "task",
            ThreadKind::Spec => "spec",
        }
    }
}

impl FromStr for ThreadKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "lead" => Ok(ThreadKind::Lead),
            "run" => Ok(ThreadKind::Run),
            "task" => Ok(ThreadKind::Task),
            "spec" => Ok(ThreadKind::Spec),
            other => Err(format!("unknown thread kind {other:?}")),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    #[default]
    RunPrivate,
    Shared,
}

impl Visibility {
    pub fn as_str(self) -> &'static str {
        match self {
            Visibility::RunPrivate => "run_private",
            Visibility::Shared => "shared",
        }
    }
}

impl FromStr for Visibility {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "run_private" => Ok(Visibility::RunPrivate),
            "shared" => Ok(Visibility::Shared),
            other => Err(format!("unknown visibility {other:?}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadState {
    Unread,
    Read,
}

impl ReadState {
    pub fn as_str(self) -> &'static str {
        match self {
            ReadState::Unread => "unread",
            ReadState::Read => "read",
        }
    }
}

impl FromStr for ReadState {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "unread" => Ok(ReadState::Unread),
            "read" => Ok(ReadState::Read),
            other => Err(format!("unknown read state {other:?}")),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputKind {
    #[default]
    Delivery,
    Builder,
    Steer,
    WaitResult,
    StartPack,
    InitialContext,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SubEvent {
    Started {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
    },
    Ended {
        how: SubEnd,
    },
    Partial {
        why: Partial,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SubEnd {
    Completed {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        summary: Option<String>,
    },
    Failed {
        detail: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Partial {
    SummaryOnly,
    Unattributed,
    Gap { detail: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TurnEnd {
    Completed,
    Failed { detail: String },
    Interrupted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionBrief {
    pub kind: String,
    pub text: String,
}

impl ActionBrief {
    pub fn of(request: &Request) -> Self {
        let (kind, text) = match request {
            Request::Tool { call, .. } => {
                let name = serde_json::to_value(call)
                    .ok()
                    .and_then(|v| v.as_object().and_then(|o| o.keys().next().cloned()))
                    .unwrap_or_else(|| "tool".into());
                ("tool", name)
            }
            Request::Command { command, .. } => ("command", clip(command, 300)),
            Request::Egress {
                host, method, path, ..
            } => ("egress", format!("{method} {host}{path}")),
            Request::Merge { task } => ("merge", format!("merge {task}")),
            Request::EnvironmentHttp(op) => ("tool", format!("env_http {}", op.environment)),
        };
        Self {
            kind: kind.into(),
            text,
        }
    }
}

fn clip(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &text[..i]),
        None => text.to_owned(),
    }
}

pub fn bound_output(text: String) -> String {
    if text.len() <= MAX_TOOL_RESULT_BYTES {
        return text;
    }
    let mut end = MAX_TOOL_RESULT_BYTES;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}… [truncated {} bytes]", &text[..end], text.len() - end)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Step {
    Proposed,
    Classified { risk: Risk, why: String },
    Allowed,
    Held,
    Approved,
    Denied,
    CarriedOut,
    Failed { error: String },
    EnvironmentHttp(Box<crate::environment::http::HttpEvidence>),
}

impl Step {
    pub fn of(event: &ActionEvent) -> Step {
        match event {
            ActionEvent::Classified(c) => Step::Classified {
                risk: c.risk,
                why: c.why.clone(),
            },
            ActionEvent::Allowed => Step::Allowed,
            ActionEvent::Held => Step::Held,
            ActionEvent::Approved => Step::Approved,
            ActionEvent::Denied => Step::Denied,
            ActionEvent::CarriedOut => Step::CarriedOut,
            ActionEvent::Failed { error } | ActionEvent::Refused { error } => Step::Failed {
                error: error.clone(),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionStep {
    pub at: Timestamp,
    pub step: Step,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ItemBody {
    Input {
        kind: InputKind,
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        inbox: Vec<InboxItemId>,
    },
    Text {
        text: String,
    },
    Thinking {
        text: String,
    },
    ToolCall {
        call: String,
        name: String,
        input: serde_json::Value,
    },
    ToolOutput {
        call: String,
        chunk: String,
    },
    ToolResult {
        call: String,
        output: String,
        is_error: bool,
    },
    Command {
        call: String,
        command: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        exit_code: Option<i64>,
        #[serde(default)]
        is_error: bool,
    },
    FileChange {
        call: String,
        changes: serde_json::Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status: Option<String>,
        #[serde(default)]
        is_error: bool,
    },
    SubagentStart {
        call: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        child_run: Option<RunId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
    },
    SubagentEnd {
        call: String,
        how: SubEnd,
    },
    Action {
        action: ActionId,
        brief: ActionBrief,
        steps: Vec<ActionStep>,
    },
    Compaction {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    ModelChange {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<DriverId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort: Option<Effort>,
    },
    Warning {
        text: String,
    },
    Error {
        detail: String,
    },
    CaptureGap {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        call: Option<String>,
        why: Partial,
    },
    Usage {
        usage: Usage,
    },
    TurnStarted,
    TurnEnded {
        how: TurnEnd,
    },
    Post {
        comment: CommentId,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        in_reply_to: Option<CommentId>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<FileId>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        mentions: Vec<AgentId>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        evidence: Vec<EvidenceId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        line: Option<Box<Line>>,
    },
    LeadMessage {
        message: MessageId,
        route: Route,
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<FileId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        in_reply_to: Option<MessageId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        question: Option<Question>,
    },
    LeadReport {
        task: TaskId,
        seq: Seq,
        outcome: Outcome,
        summary: String,
    },
    TaskOpened {
        title: String,
        ask: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<FileId>,
    },
    Report {
        outcome: Outcome,
        summary: String,
        #[serde(default)]
        coverage: usize,
    },
    Review {
        verdict: Verdict,
    },
    Progress {
        note: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        done: Option<Percent>,
    },
    Evidence {
        evidence: EvidenceId,
        summary: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file: Option<FileId>,
    },
    TaskNote {
        kind: String,
        text: String,
    },
}

impl ItemBody {
    pub fn kind_name(&self) -> &'static str {
        match self {
            ItemBody::Input { .. } => "input",
            ItemBody::Text { .. } => "text",
            ItemBody::Thinking { .. } => "thinking",
            ItemBody::ToolCall { .. } => "tool_call",
            ItemBody::ToolOutput { .. } => "tool_output",
            ItemBody::ToolResult { .. } => "tool_result",
            ItemBody::Command { .. } => "command",
            ItemBody::FileChange { .. } => "file_change",
            ItemBody::SubagentStart { .. } => "subagent_start",
            ItemBody::SubagentEnd { .. } => "subagent_end",
            ItemBody::Action { .. } => "action",
            ItemBody::Compaction { .. } => "compaction",
            ItemBody::ModelChange { .. } => "model_change",
            ItemBody::Warning { .. } => "warning",
            ItemBody::Error { .. } => "error",
            ItemBody::CaptureGap { .. } => "capture_gap",
            ItemBody::Usage { .. } => "usage",
            ItemBody::TurnStarted => "turn_started",
            ItemBody::TurnEnded { .. } => "turn_ended",
            ItemBody::Post { .. } => "post",
            ItemBody::LeadMessage { .. } => "lead_message",
            ItemBody::LeadReport { .. } => "lead_report",
            ItemBody::TaskOpened { .. } => "task_opened",
            ItemBody::Report { .. } => "report",
            ItemBody::Review { .. } => "review",
            ItemBody::Progress { .. } => "progress",
            ItemBody::Evidence { .. } => "evidence",
            ItemBody::TaskNote { .. } => "task_note",
        }
    }

    pub fn search_text(&self) -> String {
        match self {
            ItemBody::Input {
                kind: InputKind::StartPack,
                ..
            } => String::new(),
            ItemBody::Input { text, .. }
            | ItemBody::Text { text }
            | ItemBody::Thinking { text }
            | ItemBody::Post { text, .. }
            | ItemBody::LeadMessage { text, .. }
            | ItemBody::TaskNote { text, .. } => text.clone(),
            ItemBody::LeadReport { summary, .. } | ItemBody::Report { summary, .. } => {
                summary.clone()
            }
            ItemBody::TaskOpened { title, ask, .. } => format!("{title} {ask}"),
            ItemBody::Review { verdict } => match verdict {
                Verdict::Accept => "accepted".into(),
                Verdict::SendBack { note, .. } => note.clone(),
                Verdict::Discard { reason } => reason.clone(),
            },
            ItemBody::Progress { note, .. } => note.clone(),
            ItemBody::Evidence { summary, .. } => summary.clone(),
            ItemBody::ToolCall { name, input, .. } => format!("{name} {input}"),
            ItemBody::ToolResult { output, .. } => output.clone(),
            ItemBody::Command {
                command, output, ..
            } => match output {
                Some(out) if !out.is_empty() => format!("{command}\n{out}"),
                _ => command.clone(),
            },
            ItemBody::FileChange {
                changes, status, ..
            } => match status {
                Some(s) => format!("{changes} {s}"),
                None => changes.to_string(),
            },
            ItemBody::SubagentStart {
                description, kind, ..
            } => description
                .clone()
                .or_else(|| kind.clone())
                .unwrap_or_default(),
            ItemBody::SubagentEnd { how, .. } => match how {
                SubEnd::Completed { summary } => summary.clone().unwrap_or_default(),
                SubEnd::Failed { detail } => detail.clone(),
            },
            ItemBody::Action { brief, .. } => format!("{} {}", brief.kind, brief.text),
            ItemBody::Compaction { detail } => detail.clone().unwrap_or_default(),
            ItemBody::Warning { text } => text.clone(),
            ItemBody::Error { detail } => detail.clone(),
            ItemBody::CaptureGap {
                why: Partial::Gap { detail },
                ..
            } => detail.clone(),
            ItemBody::TurnEnded {
                how: TurnEnd::Failed { detail },
            } => detail.clone(),
            _ => String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewThreadItem {
    pub thread: String,
    pub thread_kind: ThreadKind,
    pub item_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver_id: Option<DriverId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_call: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<AgentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<TaskId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<u32>,
    pub author: String,
    pub at: Timestamp,
    pub visibility: Visibility,
    #[serde(default)]
    pub streaming: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_state: Option<ReadState>,
    pub body: ItemBody,
}

impl NewThreadItem {
    pub fn for_run(
        key: &ThreadKey,
        run_id: RunId,
        item_id: impl Into<String>,
        at: Timestamp,
        body: ItemBody,
    ) -> Self {
        Self {
            thread: key.to_string(),
            thread_kind: ThreadKind::Run,
            item_id: item_id.into(),
            run_id: Some(run_id),
            driver_id: Some(key.driver),
            parent_call: key.call.clone(),
            agent_id: Some(key.agent),
            task_id: None,
            turn: None,
            author: key.agent.to_string(),
            at,
            visibility: Visibility::RunPrivate,
            streaming: false,
            read_state: None,
            body,
        }
    }

    pub fn for_task(
        task: TaskId,
        item_id: impl Into<String>,
        agent_id: Option<AgentId>,
        author: impl Into<String>,
        at: Timestamp,
        body: ItemBody,
    ) -> Self {
        Self {
            thread: task.to_string(),
            thread_kind: ThreadKind::Task,
            item_id: item_id.into(),
            run_id: None,
            driver_id: None,
            parent_call: None,
            agent_id,
            task_id: Some(task),
            turn: None,
            author: author.into(),
            at,
            visibility: Visibility::Shared,
            streaming: false,
            read_state: None,
            body,
        }
    }

    pub fn for_lead(
        item_id: impl Into<String>,
        agent_id: Option<AgentId>,
        task_id: Option<TaskId>,
        author: impl Into<String>,
        at: Timestamp,
        body: ItemBody,
    ) -> Self {
        Self {
            thread: "lead".into(),
            thread_kind: ThreadKind::Lead,
            item_id: item_id.into(),
            run_id: None,
            driver_id: None,
            parent_call: None,
            agent_id,
            task_id,
            turn: None,
            author: author.into(),
            at,
            visibility: Visibility::Shared,
            streaming: false,
            read_state: None,
            body,
        }
    }

    pub fn for_spec(
        thread: impl Into<String>,
        item_id: impl Into<String>,
        agent_id: Option<AgentId>,
        author: impl Into<String>,
        at: Timestamp,
        body: ItemBody,
    ) -> Self {
        Self {
            thread: thread.into(),
            thread_kind: ThreadKind::Spec,
            item_id: item_id.into(),
            run_id: None,
            driver_id: None,
            parent_call: None,
            agent_id,
            task_id: None,
            turn: None,
            author: author.into(),
            at,
            visibility: Visibility::Shared,
            streaming: false,
            read_state: None,
            body,
        }
    }

    pub fn into_stored(self, position: Pos) -> ThreadItem {
        ThreadItem {
            thread: self.thread,
            thread_kind: self.thread_kind,
            position,
            item_id: self.item_id,
            run_id: self.run_id,
            driver_id: self.driver_id,
            parent_call: self.parent_call,
            agent_id: self.agent_id,
            task_id: self.task_id,
            turn: self.turn,
            author: self.author,
            at: self.at,
            visibility: self.visibility,
            streaming: self.streaming,
            read_state: self.read_state,
            body: self.body,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadItem {
    pub thread: String,
    pub thread_kind: ThreadKind,
    pub position: Pos,
    pub item_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver_id: Option<DriverId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_call: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<AgentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<TaskId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<u32>,
    pub author: String,
    pub at: Timestamp,
    pub visibility: Visibility,
    #[serde(default)]
    pub streaming: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_state: Option<ReadState>,
    pub body: ItemBody,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ThreadKey {
    pub agent: AgentId,
    pub driver: DriverId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call: Option<String>,
}

impl ThreadKey {
    pub fn driver(agent: AgentId, driver: DriverId) -> Self {
        Self {
            agent,
            driver,
            call: None,
        }
    }

    pub fn child(&self, call: impl Into<String>) -> Self {
        Self {
            call: Some(call.into()),
            ..self.clone()
        }
    }

    pub fn parent(&self) -> Self {
        Self {
            call: None,
            ..self.clone()
        }
    }

    pub fn is_child(&self) -> bool {
        self.call.is_some()
    }

    pub fn is_unattributed(&self) -> bool {
        self.call
            .as_deref()
            .is_some_and(|c| c.starts_with(UNATTRIBUTED_PREFIX))
    }
}

impl fmt::Display for ThreadKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.agent, self.driver)?;
        if let Some(call) = &self.call {
            write!(f, "/{call}")?;
        }
        Ok(())
    }
}

impl FromStr for ThreadKey {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let mut parts = s.trim().splitn(3, '/');
        let (Some(agent), Some(driver)) = (parts.next(), parts.next()) else {
            return Err(format!(
                "{s:?} is not a thread: write agt_…/drv_… and, for a subagent, /<call id>"
            ));
        };
        Ok(Self {
            agent: agent.parse().map_err(|e| format!("{agent:?}: {e}"))?,
            driver: driver.parse().map_err(|e| format!("{driver:?}: {e}"))?,
            call: parts.next().filter(|c| !c.is_empty()).map(str::to_owned),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ThreadAddress {
    Run(ThreadKey),
    Named(String),
}

impl ThreadAddress {
    pub fn lead() -> Self {
        Self::Named("lead".into())
    }

    pub fn task(id: TaskId) -> Self {
        Self::Named(id.to_string())
    }

    pub fn run_key(&self) -> Option<&ThreadKey> {
        match self {
            Self::Run(k) => Some(k),
            Self::Named(_) => None,
        }
    }

    pub fn thread_name(&self) -> String {
        match self {
            Self::Run(k) => k.to_string(),
            Self::Named(s) => s.clone(),
        }
    }
}

impl From<ThreadKey> for ThreadAddress {
    fn from(key: ThreadKey) -> Self {
        Self::Run(key)
    }
}

impl fmt::Display for ThreadAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Run(k) => k.fmt(f),
            Self::Named(s) => f.write_str(s),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slice {
    pub rows: Vec<ThreadItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<Pos>,
    pub more: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Capture {
    Whole,
    Partial { why: Vec<Partial> },
}

impl Capture {
    pub fn is_partial(&self) -> bool {
        matches!(self, Capture::Partial { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadState {
    Running,
    Idle,
    Ended,
    Failed,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadInfo {
    pub key: ThreadKey,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<HarnessId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<Effort>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<Timestamp>,
    pub state: ThreadState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub how: Option<String>,
    pub entries: u64,
    pub capture: Capture,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub historical: bool,
    #[serde(default)]
    pub terminal: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct View {
    pub blocks: Vec<Block>,
    by_item: HashMap<String, usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stamp {
    pub at: Timestamp,
    pub turn: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Pack(Stamp, String),
    Input(Stamp, InputKind, String, Option<ReadState>),
    Text(Stamp, String),
    Thinking(Stamp, String),
    Tool(Tool),
    Subagent(Subagent),
    Action(ActionBlock),
    Compaction(Stamp, Option<String>),
    Warning(Stamp, String),
    Error(Stamp, String),
    CaptureGap(Stamp, Partial),
    TurnStarted(Stamp),
    TurnEnded(Stamp, TurnEnd),
    DriverChanged(Stamp, Option<DriverId>),
    LeadMessage {
        at: Timestamp,
        message: MessageId,
        route: Route,
        text: String,
        attachments: Vec<FileId>,
        question: Option<Question>,
    },
    LeadReport {
        at: Timestamp,
        task: TaskId,
        seq: Seq,
        outcome: Outcome,
        summary: String,
    },
    Post {
        at: Timestamp,
        author: String,
        comment: CommentId,
        text: String,
        attachments: Vec<FileId>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tool {
    pub at: Timestamp,
    pub turn: Option<u32>,
    pub call: String,
    pub name: String,
    pub input: serde_json::Value,
    pub live: String,
    pub result: Option<(String, bool)>,
}

impl Tool {
    pub fn spawns(&self) -> bool {
        spawns_subagent(&self.name)
    }
}

pub fn spawns_subagent(tool: &str) -> bool {
    let tool = tool.rsplit("__").next().unwrap_or(tool);
    matches!(
        tool,
        "Agent" | "Task" | "invoke_subagent" | "spawn_agent" | "spawnAgent"
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subagent {
    pub at: Timestamp,
    pub turn: Option<u32>,
    pub call: String,
    pub kind: Option<String>,
    pub description: Option<String>,
    pub model: Option<String>,
    pub agent: Option<String>,
    pub ended: Option<(Timestamp, SubEnd)>,
    pub partial: Vec<Partial>,
}

impl Subagent {
    pub fn key(&self, parent: &ThreadKey) -> ThreadKey {
        parent.child(self.call.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionBlock {
    pub at: Timestamp,
    pub action: ActionId,
    pub brief: ActionBrief,
    pub steps: Vec<(Timestamp, Step)>,
}

impl ActionBlock {
    pub fn standing(&self) -> &Step {
        self.steps
            .iter()
            .rev()
            .map(|(_, s)| s)
            .find(|s| !matches!(s, Step::Classified { .. }))
            .or_else(|| self.steps.last().map(|(_, s)| s))
            .unwrap_or(&Step::Proposed)
    }
}

impl View {
    pub fn push(&mut self, row: ThreadItem) {
        let stamp = Stamp {
            at: row.at,
            turn: row.turn,
        };
        let key = row.item_id;
        match row.body {
            ItemBody::Input {
                kind: InputKind::StartPack,
                text,
                ..
            } => self.upsert_block(key, Block::Pack(stamp, text)),
            ItemBody::Input { kind, text, .. } => {
                self.upsert_block(key, Block::Input(stamp, kind, text, row.read_state))
            }
            ItemBody::Text { text } => self.upsert_block(key, Block::Text(stamp, text)),
            ItemBody::Thinking { text } => self.upsert_block(key, Block::Thinking(stamp, text)),
            ItemBody::ToolCall { call, name, input } => self.upsert_block(
                key,
                Block::Tool(Tool {
                    at: stamp.at,
                    turn: stamp.turn,
                    call,
                    name,
                    input,
                    live: String::new(),
                    result: None,
                }),
            ),
            ItemBody::ToolOutput { call, chunk } => {
                if let Some(t) = self.tool(&call) {
                    t.live.push_str(&chunk);
                }
            }
            ItemBody::ToolResult {
                call,
                output,
                is_error,
            } => {
                if let Some(t) = self.tool(&call) {
                    t.result = Some((output, is_error));
                }
            }
            ItemBody::Command {
                call,
                command,
                cwd,
                output,
                exit_code,
                is_error,
            } => {
                let input = serde_json::json!({ "command": command, "cwd": cwd });
                let (live, result) = if row.streaming {
                    (output.unwrap_or_default(), None)
                } else {
                    let out = output.unwrap_or_else(|| match exit_code {
                        Some(code) => format!("exit code {code}"),
                        None => String::new(),
                    });
                    (String::new(), Some((out, is_error)))
                };
                self.upsert_block(
                    key,
                    Block::Tool(Tool {
                        at: stamp.at,
                        turn: stamp.turn,
                        call,
                        name: "command".into(),
                        input,
                        live,
                        result,
                    }),
                );
            }
            ItemBody::FileChange {
                call,
                changes,
                status,
                is_error,
            } => {
                let result = if !row.streaming {
                    Some((status.unwrap_or_else(|| "completed".into()), is_error))
                } else {
                    None
                };
                self.upsert_block(
                    key,
                    Block::Tool(Tool {
                        at: stamp.at,
                        turn: stamp.turn,
                        call,
                        name: "file_change".into(),
                        input: serde_json::json!({ "changes": changes }),
                        live: String::new(),
                        result,
                    }),
                );
            }
            ItemBody::SubagentStart {
                call,
                kind,
                description,
                model,
                agent,
                ..
            } => {
                let s = self.ensure_subagent(stamp, call);
                s.kind = kind.or(s.kind.take());
                s.description = description.or(s.description.take());
                s.model = model.or(s.model.take());
                s.agent = agent.or(s.agent.take());
            }
            ItemBody::SubagentEnd { call, how } => {
                let at = stamp.at;
                let s = self.ensure_subagent(stamp, call);
                s.ended = Some((at, how));
            }
            ItemBody::CaptureGap {
                call: Some(call),
                why,
            } => {
                let s = self.ensure_subagent(stamp, call);
                if !s.partial.contains(&why) {
                    s.partial.push(why);
                }
            }
            ItemBody::CaptureGap { call: None, why } => {
                self.upsert_block(key, Block::CaptureGap(stamp, why));
            }
            ItemBody::Action {
                action,
                brief,
                steps,
            } => {
                if self.by_item.contains_key(&key) {
                    let at = steps.first().map_or(stamp.at, |s| s.at);
                    let block = Block::Action(ActionBlock {
                        at,
                        action,
                        brief,
                        steps: steps.into_iter().map(|s| (s.at, s.step)).collect(),
                    });
                    self.upsert_block(key, block);
                } else if let Some(existing) = self.blocks.iter_mut().rev().find_map(|b| match b {
                    Block::Action(a) if a.action == action => Some(a),
                    _ => None,
                }) {
                    for s in steps {
                        existing.steps.push((s.at, s.step));
                    }
                    let idx = self
                        .blocks
                        .iter()
                        .rposition(|b| matches!(b, Block::Action(a) if a.action == action))
                        .unwrap();
                    self.by_item.insert(key, idx);
                } else {
                    let at = steps.first().map_or(stamp.at, |s| s.at);
                    let block = Block::Action(ActionBlock {
                        at,
                        action,
                        brief,
                        steps: steps.into_iter().map(|s| (s.at, s.step)).collect(),
                    });
                    self.upsert_block(key, block);
                }
            }
            ItemBody::Compaction { detail } => {
                self.upsert_block(key, Block::Compaction(stamp, detail));
            }
            ItemBody::ModelChange { from, .. } => {
                self.upsert_block(key, Block::DriverChanged(stamp, from));
            }
            ItemBody::Warning { text } => {
                self.upsert_block(key, Block::Warning(stamp, text));
            }
            ItemBody::Error { detail } => {
                self.upsert_block(key, Block::Error(stamp, detail));
            }
            ItemBody::Usage { .. } => {}
            ItemBody::TurnStarted => self.upsert_block(key, Block::TurnStarted(stamp)),
            ItemBody::TurnEnded { how } => self.upsert_block(key, Block::TurnEnded(stamp, how)),
            ItemBody::LeadMessage {
                message,
                route,
                text,
                attachments,
                question,
                ..
            } => self.upsert_block(
                key,
                Block::LeadMessage {
                    at: stamp.at,
                    message,
                    route,
                    text,
                    attachments,
                    question,
                },
            ),
            ItemBody::LeadReport {
                task,
                seq,
                outcome,
                summary,
            } => self.upsert_block(
                key,
                Block::LeadReport {
                    at: stamp.at,
                    task,
                    seq,
                    outcome,
                    summary,
                },
            ),
            ItemBody::Post {
                comment,
                text,
                attachments,
                ..
            } => self.upsert_block(
                key,
                Block::Post {
                    at: stamp.at,
                    author: row.author,
                    comment,
                    text,
                    attachments,
                },
            ),
            ItemBody::TaskOpened { title, ask, .. } => {
                self.upsert_block(key, Block::Text(stamp, format!("{title}\n{ask}")));
            }
            ItemBody::Report { summary, .. } => {
                self.upsert_block(key, Block::Text(stamp, summary));
            }
            ItemBody::Review { verdict } => {
                let text = match verdict {
                    Verdict::Accept => "Accepted".into(),
                    Verdict::SendBack { note, .. } => format!("Sent back: {note}"),
                    Verdict::Discard { reason } => format!("Discarded: {reason}"),
                };
                self.upsert_block(key, Block::Text(stamp, text));
            }
            ItemBody::Progress { note, done } => {
                let text = match done {
                    Some(p) => format!("Progress ({}%): {note}", p.value()),
                    None => note,
                };
                self.upsert_block(key, Block::Text(stamp, text));
            }
            ItemBody::Evidence { summary, .. } => {
                self.upsert_block(key, Block::Text(stamp, summary));
            }
            ItemBody::TaskNote { text, .. } => {
                self.upsert_block(key, Block::Text(stamp, text));
            }
        }
    }

    pub fn extend(&mut self, rows: impl IntoIterator<Item = ThreadItem>) {
        for row in rows {
            self.push(row);
        }
    }

    fn upsert_block(&mut self, key: String, block: Block) {
        if let Some(&idx) = self.by_item.get(&key) {
            self.blocks[idx] = block;
            return;
        }
        let idx = self.blocks.len();
        self.blocks.push(block);
        self.by_item.insert(key, idx);
    }

    fn tool(&mut self, call: &str) -> Option<&mut Tool> {
        self.blocks.iter_mut().rev().find_map(|b| match b {
            Block::Tool(t) if t.call == call => Some(t),
            _ => None,
        })
    }

    fn ensure_subagent(&mut self, at: Stamp, call: String) -> &mut Subagent {
        let found = self
            .blocks
            .iter()
            .position(|b| matches!(b, Block::Subagent(s) if s.call == call));
        let index = found.unwrap_or_else(|| {
            self.blocks.push(Block::Subagent(Subagent {
                at: at.at,
                turn: at.turn,
                call,
                kind: None,
                description: None,
                model: None,
                agent: None,
                ended: None,
                partial: Vec::new(),
            }));
            self.blocks.len() - 1
        });
        match &mut self.blocks[index] {
            Block::Subagent(s) => s,
            _ => unreachable!("inserted a subagent block"),
        }
    }

    pub fn subagent_of(&self, call: &str) -> Option<&Subagent> {
        self.blocks.iter().find_map(|b| match b {
            Block::Subagent(s) if s.call == call => Some(s),
            _ => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::id::{AgentId, DriverId};

    fn item(pos: u64, id: &str, body: ItemBody) -> ThreadItem {
        let key = ThreadKey::driver(AgentId::from_u128(1), DriverId::from_u128(1));
        NewThreadItem::for_run(
            &key,
            RunId::from_u128(1),
            id,
            Timestamp::from_millis(pos),
            body,
        )
        .into_stored(Pos(pos))
    }

    #[test]
    fn a_key_reads_back_whatever_the_call_holds() {
        let agent = AgentId::from_u128(3);
        let driver = DriverId::from_u128(4);
        for call in [None, Some("toolu_01"), Some("agent:ab12"), Some("a/b:c")] {
            let key = ThreadKey {
                agent,
                driver,
                call: call.map(str::to_owned),
            };
            assert_eq!(key.to_string().parse::<ThreadKey>().unwrap(), key);
        }
        assert!("agt_1".parse::<ThreadKey>().is_err());
    }

    #[test]
    fn a_view_updates_streamed_items_in_place_and_folds_calls_and_actions() {
        let mut view = View::default();
        let mut partial = item(1, "m1", ItemBody::Text { text: "Hel".into() });
        partial.streaming = true;
        view.push(partial);
        view.push(item(
            1,
            "m1",
            ItemBody::Text {
                text: "Hello".into(),
            },
        ));
        view.push(item(
            2,
            "c1",
            ItemBody::ToolCall {
                call: "c1".into(),
                name: "Bash".into(),
                input: serde_json::json!({"command": "ls"}),
            },
        ));
        view.push(item(
            3,
            "c1:out",
            ItemBody::ToolOutput {
                call: "c1".into(),
                chunk: "a\n".into(),
            },
        ));
        view.push(item(
            4,
            "c1:res",
            ItemBody::ToolResult {
                call: "c1".into(),
                output: "a\nb\n".into(),
                is_error: false,
            },
        ));
        view.push(item(
            5,
            "sub:c2:start",
            ItemBody::SubagentStart {
                call: "c2".into(),
                child_run: Some(RunId::subagent(RunId::from_u128(1), "c2")),
                kind: Some("Explore".into()),
                description: Some("look".into()),
                model: None,
                agent: None,
            },
        ));
        view.push(item(
            6,
            "sub:c2:end",
            ItemBody::SubagentEnd {
                call: "c2".into(),
                how: SubEnd::Completed { summary: None },
            },
        ));
        let action_id = ActionId::from_u128(9);
        view.push(item(
            7,
            "action:9",
            ItemBody::Action {
                action: action_id,
                brief: ActionBrief {
                    kind: "command".into(),
                    text: "ls".into(),
                },
                steps: vec![
                    ActionStep {
                        at: Timestamp::from_millis(7),
                        step: Step::Proposed,
                    },
                    ActionStep {
                        at: Timestamp::from_millis(8),
                        step: Step::Held,
                    },
                    ActionStep {
                        at: Timestamp::from_millis(9),
                        step: Step::Approved,
                    },
                ],
            },
        ));
        assert_eq!(view.blocks.len(), 4, "{:#?}", view.blocks);
        assert!(matches!(&view.blocks[0], Block::Text(_, t) if t == "Hello"));
        let Block::Tool(t) = &view.blocks[1] else {
            panic!()
        };
        assert_eq!(t.live, "a\n");
        assert_eq!(t.result, Some(("a\nb\n".into(), false)));
        assert!(view.subagent_of("c2").unwrap().ended.is_some());
        let Block::Action(a) = &view.blocks[3] else {
            panic!()
        };
        assert_eq!(a.steps.len(), 3);
        assert_eq!(a.standing(), &Step::Approved);
    }

    #[test]
    fn bound_output_truncates_on_utf8_boundary() {
        let s = "é".repeat(MAX_TOOL_RESULT_BYTES);
        let bounded = bound_output(s);
        assert!(bounded.contains("truncated"));
        assert!(bounded.len() < MAX_TOOL_RESULT_BYTES + 64);
    }
}
