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
        "command" | "Bash" | "shell" | "exec_command" | "local_shell" | "run_command"
        | "run_shell_command" | "commandExecution" | "command_execution" | "execute_command"
        | "BashOutput" => Kind::Command,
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

    pub fn holds_call(&self, call: &str) -> bool {
        self.tools().any(|t| t.call == call)
    }

    pub fn running(&self) -> bool {
        self.tools().any(|t| t.result.is_none() && !is_parked(t))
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
        self.summary_with(self.edits().len())
    }

    pub fn command_count(&self) -> usize {
        self.parts
            .iter()
            .filter(|p| match p {
                Part::Thinking { .. } => false,
                Part::Call { .. } => true,
                Part::Outcome(a) => !self.tools().any(|tool| answers(a, tool)),
            })
            .count()
    }

    pub(super) fn summary_with(&self, files: usize) -> String {
        let commands = self.command_count();
        if commands == 0 {
            return "Thought".into();
        }
        let prefix = match files {
            0 => "Ran".into(),
            1 => "Changed 1 file and ran".into(),
            n => format!("Changed {n} files and ran"),
        };
        format!(
            "{prefix} {commands} command{}",
            if commands == 1 { "" } else { "s" }
        )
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

pub(super) fn file_read(part: &Part, from: FileFrom) -> Option<FileRead> {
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub path: String,
    pub from: FileFrom,
    pub diff: String,
}

pub(super) fn combine(edits: impl IntoIterator<Item = Edit>) -> Vec<Edit> {
    let mut out: Vec<Edit> = Vec::new();
    for edit in edits {
        if let Some(old) = out
            .iter_mut()
            .find(|e| e.path == edit.path && e.from == edit.from)
        {
            old.diff.push('\n');
            old.diff.push_str(&edit.diff);
        } else {
            out.push(edit);
        }
    }
    out
}

fn patch(input: &Value) -> String {
    if let Some(diff) = input["diff"].as_str() {
        let prefix = match input["kind"]["type"]
            .as_str()
            .or_else(|| input["kind"].as_str())
        {
            Some("add") => "+",
            Some("delete") => "-",
            _ => return diff.to_owned(),
        };
        return diff
            .lines()
            .map(|line| format!("{prefix}{line}"))
            .collect::<Vec<_>>()
            .join("\n");
    }
    if let Some(edits) = input["edits"].as_array() {
        return edits.iter().map(patch).collect::<Vec<_>>().join("\n");
    }
    let mut lines = Vec::new();
    for (prefix, keys) in [
        ("-", ["old_string", "old_str", "oldText"]),
        ("+", ["new_string", "new_str", "content"]),
    ] {
        if let Some(text) = keys.iter().find_map(|k| input[*k].as_str()) {
            lines.extend(text.lines().map(|l| format!("{prefix}{l}")));
        }
    }
    lines.join("\n")
}

impl Group {
    pub fn edits(&self) -> Vec<Edit> {
        let mut edits = Vec::new();
        for part in &self.parts {
            let Part::Call { tool, outcome } = part else {
                continue;
            };
            if kind(&tool.name) != Kind::Change
                || !matches!(tool.result, Some((_, false)))
                || outcome.as_ref().is_some_and(|a| {
                    matches!(
                        a.standing(),
                        Step::Held | Step::Denied | Step::Failed { .. }
                    )
                })
            {
                continue;
            }
            let mut add = |path: String, diff: String| {
                edits.push(Edit {
                    path,
                    from: self.from,
                    diff,
                })
            };
            let input = &tool.input;
            if let Some(changes) = input["changes"].as_array() {
                for change in changes {
                    if let Some(path) = path_of(change) {
                        add(path, patch(change));
                    }
                }
            } else if let Some(path) = path_of(input) {
                add(path, patch(input));
            } else if let Some(text) = input["patch"]
                .as_str()
                .or_else(|| input["input"].as_str())
                .or_else(|| input.as_str())
            {
                for section in text.split("*** ") {
                    let Some((title, body)) = section.split_once('\n') else {
                        continue;
                    };
                    if let Some((_, path)) = title.split_once(" File: ") {
                        add(path.to_owned(), body.trim_end().to_owned());
                    }
                }
            }
        }
        combine(edits)
    }
}

pub fn is_parked(t: &Tool) -> bool {
    t.result.is_none() && short_name(&t.name) == "wait"
}

pub fn parked_words(awaiting_answer: bool) -> &'static str {
    if awaiting_answer {
        "Idle, waiting for your answer"
    } else {
        "Idle, waiting for updates"
    }
}

pub fn activity_label(t: &Tool) -> String {
    let name = short_name(&t.name);
    if kind(name) == Kind::Command
        && let Some(command) = command_of(&t.input)
    {
        let mut words = command.split_whitespace().peekable();
        while let Some(word) = words.next() {
            let word = word
                .trim_matches(['\'', '"'])
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(word);
            if word == "cd" {
                words
                    .by_ref()
                    .take_while(|w| !matches!(*w, "&&" | ";" | "||"))
                    .for_each(drop);
                continue;
            }
            if matches!(word, "env" | "sudo" | "exec" | "command")
                || word.contains('=')
                || word.starts_with('-')
            {
                continue;
            }
            if matches!(word, "bash" | "sh" | "zsh" | "pwsh" | "powershell")
                && words.peek().is_some_and(|f| f.starts_with('-'))
            {
                words.next();
                continue;
            }
            return format!("Running {word}");
        }
    }
    match name {
        "task" if t.input.get("raise").is_some() => "Creating a task",
        "task" if t.input.get("update").is_some() => "Updating a task",
        "task" if t.input.get("search").is_some() => "Searching tasks",
        "task" if t.input.get("cancel").is_some() => "Cancelling a task",
        "task" if t.input.get("size").is_some() => "Sizing a task",
        "task" => "Reading a task",
        "cannot_see" => "Reporting a visibility issue",
        "record_evidence" => "Recording the work",
        "add_evidence" => "Attaching evidence",
        "search_log" => "Searching agent log",
        "thread" => "Reading agent thread",
        "read_merge_request" => "Reading a merge request",
        "message" => "Sending a message",
        "add_file" => "Attaching a file",
        "start_process" => "Starting a process",
        "stop_process" => "Stopping a process",
        "set_preview" => "Setting the preview",
        "load_skill" => "Loading a skill",
        "cancel_job" => "Cancelling a job",
        "request_access" => "Requesting access",
        "propose_change" => "Proposing a change",
        "deploy" => "Deploying",
        "list_integrations" => "Reading integrations",
        "list_secrets" => "Listing secrets",
        "other_agents" => "Listing other agents",
        "list_codebases" => "Listing codebases",
        "add_codebase" => "Adding a codebase",
        "list_environments" | "environments" => "Listing environments",
        "env_http" => "Requesting an environment URL",
        "remote_run" => "Running a remote command",
        "remote_status" => "Checking a remote command",
        "remote_stop" => "Stopping a remote command",
        "upsert_environment" => "Updating an environment",
        "update_project_settings" => "Updating project settings",
        "link_project" => "Linking a project",
        "upsert_homebox" => "Updating Homebox",
        "raise" => "Creating a task",
        "delegate" => "Delegating a task",
        "read_log" | "log" | "read_thread" => "Reading agent log",
        "tasks" | "roadmap" => "Reading tasks",
        "ask" => "Asking a question",
        "wait" => "Waiting for updates",
        "report" => "Reporting results",
        "review" => "Reviewing work",
        "comment" => "Commenting on a task",
        "schedule" => "Scheduling work",
        "start_thread" => "Starting a thread",
        "progress" => "Updating progress",
        "merge_request" => "Reading a merge request",
        "send" => "Sending a message",
        "Agent" | "Task" | "spawn_agent" | "invoke_subagent" => "Waiting on a subagent",
        _ => {
            return match kind(name) {
                Kind::Change => "Editing files".into(),
                Kind::Read => "Reading a file".into(),
                Kind::Search => "Searching".into(),
                _ => format!("Running {}", name.replace('_', " ")),
            };
        }
    }
    .into()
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
    if kind(&t.name) != Kind::Command
        && t.call.parse::<ActionId>().is_err()
        && t.input.get("command").is_none()
    {
        return None;
    }
    let place = t.input.get("cwd")?.as_str()?;
    Some((place, command_of(&t.input)?))
}

pub fn call_line(t: &Tool) -> String {
    if let Some((place, command)) = ran_elsewhere(t) {
        return format!("{place} $ {}", one_line(&command, 400));
    }
    let short = short_name(&t.name);
    if short == "wait" {
        let mut line = "Waiting for updates".to_owned();
        if let Some(progress) = t.input.get("progress") {
            if let Some(done) = progress["done"].as_u64() {
                line.push_str(&format!(" · {done}%"))
            }
            if let Some(note) = progress["note"].as_str() {
                line.push_str(&format!(" · {}", one_line(note, 240)))
            }
        }
        return line;
    }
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
        _ if internal(t) => short.replace('_', " "),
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

fn internal(t: &Tool) -> bool {
    t.name.starts_with("mcp__x100__") || t.name.starts_with("mcp_x100_")
}

fn fields(value: &Value, depth: usize, out: &mut String) {
    let indent = "  ".repeat(depth);
    match value {
        Value::Object(map) if !map.is_empty() => {
            for (k, v) in map {
                out.push('\n');
                out.push_str(&indent);
                out.push_str(&k.replace('_', " "));
                out.push(':');
                if k == "deadline"
                    && map.contains_key("waiting_on")
                    && let Some(ms) = v.as_u64()
                {
                    out.push(' ');
                    out.push_str(&crate::words::when_full(
                        Timestamp::from_millis(ms),
                        &crate::words::local_zone(),
                    ));
                } else {
                    fields(v, depth + 1, out);
                    if k == "done"
                        && map.contains_key("note")
                        && v.as_u64().is_some_and(|n| n <= 100)
                    {
                        out.push('%');
                    }
                }
            }
        }
        Value::Array(items) if !items.is_empty() => {
            for v in items {
                out.push('\n');
                out.push_str(&indent);
                out.push('•');
                fields(v, depth + 1, out);
            }
        }
        Value::String(s) if s.contains('\n') => {
            for line in s.split('\n') {
                out.push('\n');
                if !line.is_empty() {
                    out.push_str(&indent);
                    out.push_str(line);
                }
            }
        }
        _ => {
            out.push(' ');
            match value {
                Value::Array(_) => out.push_str("(empty list)"),
                Value::Object(_) => out.push_str("(empty object)"),
                Value::String(s) if s.is_empty() => out.push_str("(empty text)"),
                Value::String(s) => out.push_str(s),
                _ => out.push_str(&value.to_string()),
            }
        }
    }
}

pub fn display_output(t: &Tool, text: &str) -> String {
    let text = super::plain(text);
    if internal(t)
        && let Ok(value @ (Value::Array(_) | Value::Object(_))) =
            serde_json::from_str::<Value>(&text)
    {
        let mut out = String::new();
        fields(&value, 0, &mut out);
        return out.trim_start().to_owned();
    }
    text
}

pub fn call_input(t: &Tool) -> String {
    if internal(t) {
        let mut out = format!("x100 {}", short_name(&t.name));
        if !t.input.is_null() && !t.input.as_object().is_some_and(|o| o.is_empty()) {
            fields(&t.input, 1, &mut out);
        }
        return out;
    }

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
    fn internal_calls_show_fields_and_multiline_results_without_changing_external_output() {
        for name in ["mcp__x100__wait", "mcp_x100_wait"] {
            let Part::Call { tool, .. } = read(
                name,
                json!({"task":"tsk_example","progress":{"done":5,"note":"Review"}}),
            ) else {
                unreachable!()
            };
            let input = call_input(&tool);
            assert!(input.starts_with("x100 wait\n"));
            assert!(input.contains("  progress:\n    done: 5%\n    note: Review"));
            assert!(input.contains("  task: tsk_example"));
            let output=json!({"arrived":"first\n\nsecond","waiting_on":"inbox","files":["log.txt","test.png"]}).to_string();
            let shown = display_output(&tool, &output);
            assert!(shown.contains("arrived:\n  first\n\n  second"));
            assert!(shown.contains("files:\n  • log.txt\n  • test.png"));
            assert!(shown.contains("waiting on: inbox"));
            assert_eq!(display_output(&tool, "plain result"), "plain result");
            let Part::Call { tool, .. } =
                read("command", json!({"command":"cat a.json","cwd":"/src"}))
            else {
                unreachable!()
            };
            assert_eq!(call_input(&tool), "/src $ cat a.json");
            assert_eq!(display_output(&tool, &output), output);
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
    fn repeated_reads_still_count_as_commands() {
        let group = Group {
            from: FileFrom::Main,
            parts: vec![
                read("Read", json!({"file_path": "one.png"})),
                read("view_image", json!({"path": "one.png"})),
                read("read_file", json!({"path": "two.txt"})),
            ],
        };
        assert_eq!(group.summary(), "Ran 3 commands");
    }

    #[test]
    fn edits_keep_their_patches_and_count_distinct_files() {
        let mut failed = read(
            "Edit",
            json!({"file_path":"lost","old_string":"xx","new_string":"yy"}),
        );
        if let Part::Call { tool, .. } = &mut failed {
            tool.result = Some(("failed".into(), true));
        }
        let g = Group {
            from: FileFrom::Main,
            parts: vec![
                read(
                    "file_change",
                    json!({"changes":[{"path":"a","kind":{"type":"add"},"diff":"hello"},{"path":"b","diff":"-old\n+new"}]}),
                ),
                read(
                    "Edit",
                    json!({"file_path":"a","old_string":"hello","new_string":"bye"}),
                ),
                failed,
            ],
        };
        assert_eq!(g.summary(), "Changed 2 files and ran 3 commands");
        assert_eq!(g.edits()[0].diff, "+hello\n-hello\n+bye");
        assert_eq!(g.edits()[1].diff, "-old\n+new");
    }
    #[test]
    fn activity_names_the_program_or_task_operation() {
        for (name, input, label) in [
            (
                "command",
                json!({"command":"bash -lc 'python3 main.py'"}),
                "Running python3",
            ),
            (
                "Bash",
                json!({"command":"cd /tmp && sed -n 3p a"}),
                "Running sed",
            ),
            (
                "mcp__x100__task",
                json!({"raise":{"title":"Demo"}}),
                "Creating a task",
            ),
            (
                "mcp_x100_task",
                json!({"read":{"task":"T-001"}}),
                "Reading a task",
            ),
            ("mcp_x100_read_log", json!({}), "Reading agent log"),
        ] {
            let Part::Call { tool, .. } = read(name, input) else {
                panic!()
            };
            assert_eq!(activity_label(&tool), label);
        }
    }
}
