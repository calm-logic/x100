use serde_json::Value;
use x100_core::id::{ActionId, FileId};
use x100_core::thread::{ActionBlock, Step, Tool};
use x100_core::time::Timestamp;
use x100_proto::FileFrom;

use super::step_words;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub parts: Vec<Part>,
    pub(super) from: FileFrom,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    Thinking {
        at: Timestamp,
        n: usize,
        text: String,
    },
    Call {
        tool: Tool,
        outcome: Option<ActionBlock>,
    },
    Outcome(ActionBlock),
}

impl Part {
    pub fn key(&self) -> String {
        match self {
            Part::Thinking { n, .. } => format!("thinking:{n}"),
            Part::Call { tool, .. } => format!("call:{}", tool.call),
            Part::Outcome(a) => format!("action:{}", a.action),
        }
    }

    pub fn failed(&self) -> bool {
        match self {
            Part::Thinking { .. } => false,
            Part::Call { tool, outcome } => {
                matches!(tool.result, Some((_, true)))
                    || outcome.as_ref().is_some_and(outcome_failed)
            }
            Part::Outcome(a) => outcome_failed(a),
        }
    }

    pub(super) fn at(&self) -> Timestamp {
        match self {
            Part::Thinking { at, .. } => *at,
            Part::Call { tool, .. } => tool.at,
            Part::Outcome(a) => a.at,
        }
    }
}

fn outcome_failed(a: &ActionBlock) -> bool {
    matches!(a.standing(), Step::Failed { .. })
}

fn outcome_denied(a: &ActionBlock) -> bool {
    matches!(a.standing(), Step::Denied)
}

pub fn outcome_line(a: &ActionBlock) -> String {
    format!("x100 {}", step_words(a.standing()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Change,
    Command,
    Read,
    Search,
    Other,
}

pub fn kind(tool: &str) -> Kind {
    let tool = short_name(tool);
    match tool {
        "Edit"
        | "Write"
        | "MultiEdit"
        | "NotebookEdit"
        | "apply_patch"
        | "applyPatch"
        | "str_replace_editor"
        | "str_replace_based_edit_tool"
        | "write_file"
        | "edit_file"
        | "fileChange"
        | "file_change"
        | "replace" => Kind::Change,
        "Bash" | "shell" | "exec_command" | "local_shell" | "run_command" | "run_shell_command"
        | "commandExecution" | "command_execution" | "execute_command" | "BashOutput" => {
            Kind::Command
        }
        "Read" | "read_file" | "view_file" | "view_image" | "LS" | "list_dir"
        | "list_directory" | "readFile" => Kind::Read,
        "Grep" | "Glob" | "grep_search" | "find_by_name" | "WebSearch" | "WebFetch"
        | "search_files" | "codebase_search" => Kind::Search,
        _ => Kind::Other,
    }
}

pub(super) fn short_name(tool: &str) -> &str {
    tool.strip_prefix("mcp_x100_")
        .unwrap_or_else(|| tool.rsplit("__").next().unwrap_or(tool))
}

impl Group {
    pub fn file_reads(&self) -> impl Iterator<Item = FileRead> + '_ {
        self.parts
            .iter()
            .filter_map(|part| file_read(part, self.from))
    }

    pub fn tools(&self) -> impl Iterator<Item = &Tool> {
        self.parts.iter().filter_map(|p| match p {
            Part::Call { tool, .. } => Some(tool),
            _ => None,
        })
    }

    pub fn running(&self) -> bool {
        self.tools().any(|t| t.result.is_none())
    }

    pub fn failures(&self) -> usize {
        self.parts.iter().filter(|p| p.failed()).count()
    }

    pub fn changes(&self) -> bool {
        self.tools().any(|t| kind(&t.name) == Kind::Change)
    }

    pub fn denied(&self) -> usize {
        self.parts
            .iter()
            .filter(|p| match p {
                Part::Call {
                    outcome: Some(a), ..
                }
                | Part::Outcome(a) => outcome_denied(a),
                _ => false,
            })
            .count()
    }

    pub fn summary(&self) -> String {
        join_and(&self.phrases()) + &tail(self.failures(), self.denied())
    }

    pub(super) fn phrases(&self) -> Vec<String> {
        let count = |k: Kind| self.tools().filter(|t| kind(&t.name) == k).count();
        let (files, commands, reads, searches, others) = (
            self.file_count(Kind::Change),
            count(Kind::Command),
            self.file_count(Kind::Read),
            count(Kind::Search),
            count(Kind::Other),
        );
        let outcomes = self
            .parts
            .iter()
            .filter(|p| matches!(p, Part::Outcome(a) if !outcome_denied(a)))
            .count();
        let thoughts = self
            .parts
            .iter()
            .filter(|p| matches!(p, Part::Thinking { .. }))
            .count();
        let plural = |n: usize, one: &str, many: &str| {
            if n == 1 {
                format!("1 {one}")
            } else {
                format!("{n} {many}")
            }
        };
        let thought = match thoughts {
            1 => "once".to_owned(),
            n => format!("{n} times"),
        };
        parts_of(&[
            (files, "Changed", plural(files, "file", "files")),
            (commands, "ran", plural(commands, "command", "commands")),
            (reads, "read", plural(reads, "file", "files")),
            (searches, "searched", plural(searches, "time", "times")),
            (others, "used", plural(others, "tool", "tools")),
            (
                outcomes,
                "took",
                plural(outcomes, "x100 action", "x100 actions"),
            ),
            (thoughts, "thought", thought),
        ])
    }

    fn file_count(&self, action: Kind) -> usize {
        let mut paths: Vec<String> = Vec::new();
        let mut unnamed = 0;
        for t in self.tools() {
            if kind(&t.name) != action {
                continue;
            }
            match path_of(&t.input) {
                Some(p) if !paths.contains(&p) => paths.push(p),
                Some(_) => {}
                None => unnamed += 1,
            }
        }
        paths.len() + unnamed
    }

    pub(super) fn attach_outcomes(&mut self) {
        let mut o = 0;
        while o < self.parts.len() {
            let Some(call) = self.unambiguous_call(o) else {
                o += 1;
                continue;
            };
            let Part::Outcome(outcome) = self.parts.remove(o) else {
                unreachable!("only an outcome has a call");
            };
            let call = if o < call { call - 1 } else { call };
            if let Part::Call { outcome: slot, .. } = &mut self.parts[call] {
                *slot = Some(outcome);
            }
        }
    }

    fn unambiguous_call(&self, o: usize) -> Option<usize> {
        let Part::Outcome(outcome) = &self.parts[o] else {
            return None;
        };
        let alike = self
            .parts
            .iter()
            .filter(|p| matches!(p, Part::Outcome(a) if a.brief == outcome.brief))
            .count();
        let mut calls = self.parts.iter().enumerate().filter(
            |(_, p)| matches!(p, Part::Call { tool, outcome: None } if answers(outcome, tool)),
        );
        match (calls.next(), calls.next(), alike) {
            (Some((call, _)), None, 1) => Some(call),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileRead {
    Path {
        path: String,
        image: bool,
        from: FileFrom,
    },
    Upload(FileId),
}

fn file_read(part: &Part, from: FileFrom) -> Option<FileRead> {
    let Part::Call { tool, outcome } = part else {
        return None;
    };
    let Some((output, false)) = &tool.result else {
        return None;
    };
    if outcome.as_ref().is_some_and(|a| {
        matches!(
            a.standing(),
            Step::Held | Step::Denied | Step::Failed { .. }
        )
    }) {
        return None;
    }
    let name = tool.name.as_str();
    if matches!(name, "mcp__x100__read_file" | "mcp_x100_read_file") {
        return tool
            .input
            .get("file")?
            .as_str()?
            .parse()
            .ok()
            .map(FileRead::Upload);
    }
    if name == "Read" && claude_read_skipped(output) {
        return None;
    }
    let keys: &[&str] = match name {
        "Read" => &["file_path"],
        "view_file" => &["AbsolutePath", "path"],
        "view_image" | "read_file" => &["path"],
        "readFile" => &["filePath", "path"],
        _ => return None,
    };
    let path = keys.iter().find_map(|key| tool.input.get(key)?.as_str())?;
    if path.is_empty() || path.contains("://") || path.starts_with("file:") {
        return None;
    }
    Some(FileRead::Path {
        path: path.to_owned(),
        image: name == "view_image",
        from,
    })
}

fn claude_read_skipped(output: &str) -> bool {
    output.starts_with("Wasted call — file unchanged since your last Read.")
        || output.starts_with("File unchanged since last read.")
        || (output.starts_with('{')
            && serde_json::from_str::<Value>(output)
                .is_ok_and(|result| result["type"] == "file_unchanged"))
}

fn answers(outcome: &ActionBlock, tool: &Tool) -> bool {
    match outcome.brief.kind.as_str() {
        "tool" => short_name(&tool.name) == outcome.brief.text,
        "command" => {
            kind(&tool.name) == Kind::Command
                && command_of(&tool.input).is_some_and(|c| c == outcome.brief.text)
        }
        _ => false,
    }
}

pub fn notable(a: &ActionBlock) -> bool {
    a.brief.kind == "merge"
        || a.steps
            .iter()
            .any(|(_, s)| matches!(s, Step::Held | Step::Approved | Step::Denied))
}

fn parts_of(each: &[(usize, &str, String)]) -> Vec<String> {
    let mut out = Vec::new();
    for (n, verb, what) in each {
        if *n == 0 {
            continue;
        }
        let verb = if out.is_empty() {
            let mut c = verb.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        } else {
            (*verb).to_owned()
        };
        out.push(format!("{verb} {what}"));
    }
    out
}

pub(super) fn tail(failed: usize, denied: usize) -> String {
    [(failed, "failed"), (denied, "denied")]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, word)| format!(" \u{b7} {n} {word}"))
        .collect()
}

pub(super) fn join_and(parts: &[String]) -> String {
    match parts {
        [] => "Did nothing".into(),
        [one] => one.clone(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

fn path_of(input: &Value) -> Option<String> {
    for key in [
        "file_path",
        "path",
        "filePath",
        "AbsolutePath",
        "filename",
        "file",
    ] {
        if let Some(p) = input.get(key).and_then(Value::as_str) {
            return Some(p.to_owned());
        }
    }
    None
}

fn command_of(input: &Value) -> Option<String> {
    for key in ["command", "cmd"] {
        match input.get(key) {
            Some(Value::String(s)) => return Some(s.clone()),
            Some(Value::Array(a)) => {
                let words: Vec<&str> = a.iter().filter_map(Value::as_str).collect();
                if let [shell, flag, script] = words.as_slice()
                    && shell.ends_with("sh")
                    && flag.starts_with('-')
                    && flag.ends_with('c')
                {
                    return Some((*script).to_owned());
                }
                return Some(words.join(" "));
            }
            _ => {}
        }
    }
    None
}

fn ran_elsewhere(t: &Tool) -> Option<(&str, String)> {
    t.call.parse::<ActionId>().ok()?;
    let place = t.input.get("cwd")?.as_str()?;
    Some((place, command_of(&t.input)?))
}

pub fn call_line(t: &Tool) -> String {
    if let Some((place, command)) = ran_elsewhere(t) {
        return format!("{place} $ {}", one_line(&command, 400));
    }
    let short = short_name(&t.name);
    if short == "report"
        && let Some(summary) = t.input.get("summary").and_then(Value::as_str)
    {
        return format!("report {}", one_line(summary, 300));
    }
    if kind(&t.name) == Kind::Command
        && let Some(c) = command_of(&t.input)
    {
        return one_line(&c, 400);
    }
    if let Some(p) = path_of(&t.input) {
        return format!("{short} {p}");
    }
    for key in [
        "pattern",
        "query",
        "url",
        "description",
        "prompt",
        "title",
        "task",
        "to",
        "on",
    ] {
        if let Some(v) = t.input.get(key).and_then(Value::as_str) {
            return format!("{short} {}", one_line(v, 300));
        }
    }
    if let Some(v) = telling(&t.input) {
        return format!("{short} {}", one_line(v, 300));
    }
    match &t.input {
        Value::Null => short.to_owned(),
        Value::Object(o) if o.is_empty() => short.to_owned(),
        other => format!("{short} {}", one_line(&other.to_string(), 300)),
    }
}

const TELLING: [&str; 8] = [
    "command", "path", "summary", "title", "note", "body", "error", "message",
];

fn telling(value: &Value) -> Option<&str> {
    let Value::Object(map) = value else {
        return None;
    };
    TELLING
        .iter()
        .find_map(|key| map.get(*key)?.as_str())
        .or_else(|| map.values().find_map(telling))
}

pub fn call_input(t: &Tool) -> String {
    if let Some((place, command)) = ran_elsewhere(t) {
        return format!("{place} $ {command}");
    }
    if kind(&t.name) == Kind::Command
        && let Some(c) = command_of(&t.input)
    {
        return c;
    }
    match &t.input {
        Value::Null => String::new(),
        other => serde_json::to_string_pretty(other).unwrap_or_else(|_| other.to_string()),
    }
}

pub fn call_output(t: &Tool) -> Option<(&str, bool)> {
    match &t.result {
        Some((text, error)) => Some((text.as_str(), *error)),
        None if !t.live.is_empty() => Some((t.live.as_str(), false)),
        None => None,
    }
}

pub fn one_line(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &flat[..i]),
        None => flat,
    }
}

pub fn clip_chars(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((i, _)) => format!("{}\n… [{} characters]", &text[..i], text.chars().count()),
        None => text.to_owned(),
    }
}

pub fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|l| one_line(l.trim_matches(['*', '#', '_', ' ']), 200))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use x100_core::tool::ToolCall;

    fn read(name: &str, input: Value) -> Part {
        Part::Call {
            outcome: None,
            tool: Tool {
                at: Timestamp::from_millis(42),
                turn: Some(1),
                call: name.to_owned(),
                name: name.to_owned(),
                input,
                live: String::new(),
                result: Some((String::new(), false)),
            },
        }
    }

    #[test]
    fn agent_attachment_reads_use_the_agent_schema_across_providers() {
        let file = FileId::from_u128(7);
        let call = json!(ToolCall::ReadFile { file });
        for name in ["mcp__x100__read_file", "mcp_x100_read_file"] {
            let part = read(name, call["read_file"].clone());
            assert_eq!(
                file_read(&part, FileFrom::Main),
                Some(FileRead::Upload(file))
            );
            assert_eq!(kind(name), Kind::Read);
            assert_eq!(
                file_read(&read(name, json!({"id": file})), FileFrom::Main),
                None
            );
        }
    }

    #[test]
    fn a_repeated_path_counts_once_in_the_read_summary() {
        let group = Group {
            from: FileFrom::Main,
            parts: vec![
                read("Read", json!({"file_path": "one.png"})),
                read("view_image", json!({"path": "one.png"})),
                read("read_file", json!({"path": "two.txt"})),
            ],
        };
        assert_eq!(group.summary(), "Read 2 files");
    }
}
