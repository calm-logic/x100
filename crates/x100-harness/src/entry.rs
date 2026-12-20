use x100_core::effort::Effort;
use x100_core::id::{AgentId, RunId};
use x100_core::run::Lease;
use x100_core::thread::{
    InputKind, ItemBody, NewThreadItem, Partial, SubEvent, ThreadKey, bound_output,
};
use x100_core::time::Timestamp;

use crate::output::{ConnectionOutput, Spent};

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub body: ItemBody,
    pub parent: Option<String>,
    pub source: Option<String>,
    pub describes: Option<String>,
    pub streaming: bool,
}

impl Entry {
    pub fn of(body: ItemBody) -> Self {
        Self {
            body,
            parent: None,
            source: None,
            describes: None,
            streaming: false,
        }
    }

    pub fn item(
        self,
        agent: AgentId,
        lease: Lease,
        at: Timestamp,
        fallback_id: impl FnOnce() -> String,
    ) -> NewThreadItem {
        let (key, run_id) = match self.parent {
            Some(call) => (
                ThreadKey::run(agent, lease.run).child(call.clone()),
                RunId::subagent(lease.run, &call),
            ),
            None => (ThreadKey::run(agent, lease.run), lease.run),
        };
        let item_id = self.source.unwrap_or_else(fallback_id);
        let mut item = NewThreadItem::for_run(&key, lease, run_id, item_id, at, bounded(self.body));
        item.streaming = self.streaming;
        item
    }
}

fn bounded(mut body: ItemBody) -> ItemBody {
    match &mut body {
        ItemBody::ToolResult { output, .. }
        | ItemBody::Command {
            output: Some(output),
            ..
        } => *output = bound_output(std::mem::take(output)),
        _ => {}
    }
    body
}

impl ConnectionOutput {
    pub fn entry(self, run: RunId) -> Result<Entry, ConnectionOutput> {
        let (parent, source, streaming, output) = match self {
            ConnectionOutput::Placed {
                parent,
                source,
                streaming,
                output,
            } => (parent, source, streaming, *output),
            other => (None, None, false, other),
        };
        let describes = match &output {
            ConnectionOutput::Subagent { call, .. } => Some(call.clone()),
            _ => None,
        };
        let body = match output {
            ConnectionOutput::Input(text) if parent.is_some() => ItemBody::Input {
                kind: InputKind::Delivery,
                text,
                inbox: Vec::new(),
            },
            ConnectionOutput::Text(text) => ItemBody::Text { text },
            ConnectionOutput::Thinking(text) => ItemBody::Thinking { text },
            ConnectionOutput::ToolCall { id, name, input } => ItemBody::ToolCall {
                call: id,
                name,
                input,
            },
            ConnectionOutput::ToolResult {
                id,
                output,
                is_error,
            } => ItemBody::ToolResult {
                call: id,
                output,
                is_error,
            },
            ConnectionOutput::Command {
                id,
                command,
                cwd,
                output,
                exit_code,
                is_error,
            } => ItemBody::Command {
                call: id,
                command,
                cwd,
                output,
                exit_code,
                is_error,
            },
            ConnectionOutput::FileChange {
                id,
                changes,
                status,
                is_error,
            } => ItemBody::FileChange {
                call: id,
                changes,
                status,
                is_error,
            },
            ConnectionOutput::Subagent { call, event } => subagent(run, call, event),
            ConnectionOutput::ModelChanged { model, effort } => ItemBody::ModelChange {
                model,
                effort: effort.as_deref().and_then(effort_named),
            },
            ConnectionOutput::CaptureGap(detail) => ItemBody::CaptureGap {
                call: None,
                why: Partial::Gap { detail },
            },
            ConnectionOutput::ModelRequest => ItemBody::ModelRequest,
            ConnectionOutput::CompactionBoundary(detail) => ItemBody::Compaction {
                detail: Some(detail),
            },
            ConnectionOutput::Warning(text) => ItemBody::Warning { text },
            ConnectionOutput::Spent(spent) => ItemBody::Usage { usage: spent.usage },
            other => return Err(other),
        };
        Ok(Entry {
            body,
            parent,
            source,
            describes,
            streaming,
        })
    }

    pub fn spent(&self) -> Option<Spent> {
        match self {
            ConnectionOutput::Spent(spent) => Some(*spent),
            ConnectionOutput::Placed { output, .. } => output.spent(),
            _ => None,
        }
    }
}

fn subagent(run: RunId, call: String, event: SubEvent) -> ItemBody {
    match event {
        SubEvent::Started {
            kind,
            description,
            model,
            agent,
        } => ItemBody::SubagentStart {
            child_run: Some(RunId::subagent(run, &call)),
            call,
            kind,
            description,
            model,
            agent,
        },
        SubEvent::Ended { how } => ItemBody::SubagentEnd { call, how },
        SubEvent::Partial { why } => ItemBody::CaptureGap {
            call: Some(call),
            why,
        },
    }
}

fn effort_named(name: &str) -> Option<Effort> {
    match name {
        "low" => Some(Effort::Low),
        "medium" => Some(Effort::Medium),
        "high" => Some(Effort::High),
        "max" | "xhigh" => Some(Effort::Max),
        _ => None,
    }
}
