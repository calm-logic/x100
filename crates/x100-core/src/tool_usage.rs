use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::id::AgentId;
use crate::thread::{InputKind, ItemBody, Pos, SubEnd, ThreadItem, is_display_read_call};
use crate::time::Timestamp;

mod shell;

pub use shell::{Shell, parse as parse_shell};

pub const SHOWN_CHARS: usize = 80;
pub const TOP_CALLS: usize = 20;

const BRIEF_KEYS: [&str; 8] = [
    "command",
    "file_path",
    "path",
    "pattern",
    "query",
    "url",
    "description",
    "prompt",
];
const TRUNCATION: &str = "… [truncated ";

pub fn tokens(text: &str) -> u64 {
    let (ascii, other) = text.chars().fold((0u64, 0u64), |(a, o), c| {
        if c.is_ascii() { (a + 1, o) } else { (a, o + 1) }
    });
    ascii.div_ceil(4) + other
}

fn output_tokens(output: &str) -> u64 {
    match truncation(output) {
        Some((kept, cut)) => tokens(kept) + cut.div_ceil(4),
        None => tokens(output),
    }
}

fn truncation(text: &str) -> Option<(&str, u64)> {
    let at = text.rfind(TRUNCATION)?;
    let cut = text[at + TRUNCATION.len()..]
        .strip_suffix(" bytes]")?
        .parse()
        .ok()?;
    Some((&text[..at], cut))
}

fn short(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(SHOWN_CHARS) {
        Some((i, _)) => format!("{}…", &line[..i]),
        None => line,
    }
}

fn brief(input: &Value) -> String {
    BRIEF_KEYS
        .iter()
        .find_map(|k| input[k].as_str())
        .map(short)
        .unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallRow {
    pub agent: AgentId,
    pub thread: String,
    pub position: Pos,
    pub call: String,
    pub at: Timestamp,
    pub tool: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    #[serde(default)]
    pub trimmed: bool,
    pub shown: String,
    pub input_tokens: u64,
    pub result_tokens: u64,
    pub answered: bool,
    pub carried_requests: u32,
    pub carried_tokens: u64,
}

pub struct Analyser {
    agent: AgentId,
    calls: Vec<CallRow>,
    index: HashMap<String, usize>,
    open: Vec<(usize, u32)>,
    requests: u32,
    fresh: bool,
    marked: bool,
}

struct Call<'a> {
    id: &'a str,
    tool: &'a str,
    shell: Option<&'a str>,
    shown: String,
    input: u64,
}

impl Analyser {
    pub fn new(agent: AgentId) -> Self {
        Self {
            agent,
            calls: Vec::new(),
            index: HashMap::new(),
            open: Vec::new(),
            requests: 0,
            fresh: true,
            marked: false,
        }
    }

    pub fn push(&mut self, item: &ThreadItem) {
        match &item.body {
            ItemBody::Input {
                kind: InputKind::StartPack,
                ..
            } => {}
            ItemBody::Input { .. } | ItemBody::TurnStarted => self.fresh = true,
            ItemBody::ModelRequest => {
                self.marked = true;
                self.requests += 1;
            }
            ItemBody::Text { .. } | ItemBody::Thinking { .. } => self.model_output(),
            ItemBody::ToolCall { call, .. } | ItemBody::ToolResult { call, .. }
                if is_display_read_call(call) => {}
            ItemBody::ToolCall { call, name, input } => {
                let shell = input["command"].as_str();
                self.call(
                    item,
                    Call {
                        id: call,
                        tool: name,
                        shell,
                        shown: brief(input),
                        input: tokens(&input.to_string()),
                    },
                );
            }
            ItemBody::ToolResult { call, output, .. } => self.answer(call, output_tokens(output)),
            ItemBody::Command {
                call,
                command,
                output,
                exit_code,
                ..
            } => {
                self.call(
                    item,
                    Call {
                        id: call,
                        tool: "shell",
                        shell: Some(command),
                        shown: short(command),
                        input: tokens(command),
                    },
                );
                if output.is_some() || exit_code.is_some() {
                    self.answer(call, output.as_deref().map_or(0, output_tokens));
                }
            }
            ItemBody::FileChange {
                call,
                changes,
                status,
                ..
            } => {
                self.call(
                    item,
                    Call {
                        id: call,
                        tool: "apply_patch",
                        shell: None,
                        shown: String::new(),
                        input: tokens(&changes.to_string()),
                    },
                );
                if let Some(status) = status {
                    self.answer(call, tokens(status));
                }
            }
            ItemBody::SubagentStart {
                call, description, ..
            } => {
                let described = description.as_deref().unwrap_or_default();
                self.call(
                    item,
                    Call {
                        id: call,
                        tool: "subagent",
                        shell: None,
                        shown: short(described),
                        input: tokens(described),
                    },
                );
            }
            ItemBody::SubagentEnd { call, how } => {
                let text = match how {
                    SubEnd::Completed { summary } => summary.as_deref().unwrap_or_default(),
                    SubEnd::Failed { detail } => detail,
                };
                self.answer(call, tokens(text));
            }
            ItemBody::Compaction { .. } => self.forget(),
            ItemBody::ConnectionStarted { from: None, .. } => {
                self.marked = false;
                self.forget();
            }
            ItemBody::ConnectionStarted { .. } => self.fresh = true,
            _ => {}
        }
    }

    pub fn finish(mut self) -> Vec<CallRow> {
        self.close_open();
        self.calls
    }

    fn model_output(&mut self) {
        if self.fresh && !self.marked {
            self.requests += 1;
            self.fresh = false;
        }
    }

    fn call(&mut self, item: &ThreadItem, call: Call) {
        self.model_output();
        if self.index.contains_key(call.id) {
            return;
        }
        let parsed = call.shell.map(parse_shell);
        self.index.insert(call.id.to_owned(), self.calls.len());
        self.calls.push(CallRow {
            agent: self.agent,
            thread: item.thread.clone(),
            position: item.position,
            call: call.id.to_owned(),
            at: item.at,
            tool: call.tool.to_owned(),
            program: parsed
                .as_ref()
                .map(|p| p.program.clone())
                .filter(|p| !p.is_empty()),
            trimmed: parsed.is_some_and(|p| p.trimmed),
            shown: call.shown,
            input_tokens: call.input,
            result_tokens: 0,
            answered: false,
            carried_requests: 0,
            carried_tokens: 0,
        });
    }

    fn answer(&mut self, call: &str, result_tokens: u64) {
        self.fresh = true;
        let Some(&at) = self.index.get(call) else {
            return;
        };
        let row = &mut self.calls[at];
        if row.answered {
            return;
        }
        row.answered = true;
        row.result_tokens = result_tokens;
        self.open.push((at, self.requests));
    }

    fn forget(&mut self) {
        self.close_open();
        self.fresh = true;
    }

    fn close_open(&mut self) {
        for (at, since) in self.open.drain(..) {
            let row = &mut self.calls[at];
            row.carried_requests = self.requests - since;
            row.carried_tokens = row.result_tokens * u64::from(row.carried_requests);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Row {
    pub name: String,
    pub calls: u64,
    pub result_tokens: u64,
    pub carried_tokens: u64,
    pub trimmed: u64,
}

impl Row {
    fn named(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    fn add(&mut self, call: &CallRow) {
        self.calls += 1;
        self.result_tokens += call.result_tokens;
        self.carried_tokens += call.carried_tokens;
        self.trimmed += u64::from(call.trimmed);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ToolUsage {
    pub input_tokens: u64,
    pub total: Row,
    pub by_tool: Vec<Row>,
    pub by_program: Vec<Row>,
    pub top_calls: Vec<CallRow>,
}

pub fn report(calls: Vec<CallRow>, input_tokens: u64, top: usize) -> ToolUsage {
    let mut total = Row::named("all");
    let mut tools: BTreeMap<String, Row> = BTreeMap::new();
    let mut programs: BTreeMap<String, Row> = BTreeMap::new();
    for call in &calls {
        total.add(call);
        tools
            .entry(call.tool.clone())
            .or_insert_with(|| Row::named(&call.tool))
            .add(call);
        if let Some(program) = &call.program {
            programs
                .entry(program.clone())
                .or_insert_with(|| Row::named(program))
                .add(call);
        }
    }
    let mut top_calls = calls;
    top_calls.sort_by(|a, b| {
        (
            b.carried_tokens,
            b.result_tokens,
            a.at,
            &a.thread,
            a.position,
        )
            .cmp(&(
                a.carried_tokens,
                a.result_tokens,
                b.at,
                &b.thread,
                b.position,
            ))
    });
    top_calls.truncate(top);
    ToolUsage {
        input_tokens,
        total,
        by_tool: ranked(tools),
        by_program: ranked(programs),
        top_calls,
    }
}

fn ranked(rows: BTreeMap<String, Row>) -> Vec<Row> {
    let mut rows: Vec<Row> = rows.into_values().collect();
    rows.sort_by(|a, b| {
        (b.carried_tokens, b.result_tokens, &a.name).cmp(&(
            a.carried_tokens,
            a.result_tokens,
            &b.name,
        ))
    });
    rows
}
