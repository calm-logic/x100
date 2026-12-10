use std::time::Duration;

use serde_json::Value;
use x100_core::effort::Effort;
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::id::RunId;
use x100_core::run::{Lease, LeaseStart, RunPurpose};
use x100_core::thread::{
    ActionBlock, Block, Capture, Partial, Stamp, Step, SubEnd, Subagent, ThreadInfo, ThreadKey,
    ThreadState, Tool, TurnEnd, View,
};
use x100_core::time::Timestamp;

use crate::words;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub key: String,
    pub item: Item,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Input {
        at: Timestamp,
        text: String,
    },
    Message {
        at: Timestamp,
        text: String,
    },
    Group(Group),
    Delegated(Tool),
    Subagent(Subagent),
    Action(ActionBlock),
    RunBoundary {
        at: Option<Timestamp>,
        title: String,
    },
    Posted(Posted),
    Separator(Stamp, Separator),
    Pack(Timestamp, usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Separator {
    TurnFailed(String),
    TurnInterrupted,
    ConnectionStarted {
        first: bool,
        model: String,
    },
    ModelChanged {
        model: String,
        effort: Option<Effort>,
    },
    Compaction(Option<String>),
    Warning(String),
    Error(String),
    CaptureGap(Partial),
}

impl Separator {
    pub fn words(&self, turn: Option<u32>) -> String {
        let n = turn.map_or(String::new(), |n| format!(" {n}"));
        match self {
            Separator::TurnFailed(detail) => {
                format!("Turn{n} failed: {}", one_line(detail, 160))
            }
            Separator::TurnInterrupted => format!("Turn{n} interrupted"),
            Separator::ConnectionStarted { first: true, model } => {
                format!("The agent's first connection, on {model}")
            }
            Separator::ConnectionStarted {
                first: false,
                model,
            } => format!("A new connection took over, on {model}"),
            Separator::ModelChanged {
                model,
                effort: Some(effort),
            } => format!(
                "The model changed to {model} at {} effort",
                words::effort(*effort)
            ),
            Separator::ModelChanged {
                model,
                effort: None,
            } => format!("The model changed to {model}"),
            Separator::Compaction(Some(detail)) => {
                format!("Compacted: {}", one_line(detail, 160))
            }
            Separator::Compaction(None) => "Context compacted".into(),
            Separator::Warning(text) => format!("Warning: {}", one_line(text, 160)),
            Separator::Error(text) => format!("Error: {}", one_line(text, 160)),
            Separator::CaptureGap(why) => {
                format!("Capture gap: {}", partial_words(std::slice::from_ref(why)))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub parts: Vec<Part>,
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

    fn at(&self) -> Timestamp {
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
        "Read" | "read_file" | "view_file" | "LS" | "list_dir" | "list_directory" | "readFile" => {
            Kind::Read
        }
        "Grep" | "Glob" | "grep_search" | "find_by_name" | "WebSearch" | "WebFetch"
        | "search_files" | "codebase_search" => Kind::Search,
        _ => Kind::Other,
    }
}

fn short_name(tool: &str) -> &str {
    tool.rsplit("__").next().unwrap_or(tool)
}

impl Group {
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

    pub fn summary(&self) -> String {
        let count = |k: Kind| self.tools().filter(|t| kind(&t.name) == k).count();
        let (files, commands, reads, searches, others) = (
            self.changed_files(),
            count(Kind::Command),
            count(Kind::Read),
            count(Kind::Search),
            count(Kind::Other),
        );
        let outcomes = self
            .parts
            .iter()
            .filter(|p| matches!(p, Part::Outcome(_)))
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
        let parts = parts_of(&[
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
        ]);
        let mut line = join_and(&parts);
        match self.failures() {
            0 => {}
            n => line.push_str(&format!(" \u{b7} {n} failed")),
        }
        line
    }

    fn changed_files(&self) -> usize {
        let mut paths: Vec<String> = Vec::new();
        let mut unnamed = 0;
        for t in self.tools() {
            if kind(&t.name) != Kind::Change {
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

    fn attach_outcomes(&mut self) {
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

fn join_and(parts: &[String]) -> String {
    match parts {
        [] => "Did nothing".into(),
        [one] => one.clone(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

fn path_of(input: &Value) -> Option<String> {
    for key in ["file_path", "path", "filePath", "filename", "file"] {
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

pub fn call_line(t: &Tool) -> String {
    let short = t.name.rsplit("__").next().unwrap_or(&t.name);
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Posted {
    pub by: By,
    pub at: Timestamp,
    pub text: String,
    pub files: Vec<x100_core::file::FileRef>,
    pub question: Option<x100_core::id::MessageId>,
    pub answered: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum By {
    Builder,
    Thread,
    Named(String),
}

impl Posted {
    pub fn label(&self) -> Option<&str> {
        match &self.by {
            By::Named(name) => Some(name),
            By::Builder | By::Thread => None,
        }
    }

    pub fn builder(&self) -> bool {
        self.by == By::Builder
    }
}

impl Item {
    pub fn at(&self) -> Option<Timestamp> {
        match self {
            Self::Input { at, .. } | Self::Message { at, .. } | Self::Pack(at, _) => Some(*at),
            Self::Posted(msg) => Some(msg.at),
            Self::Group(g) => g.parts.first().map(Part::at),
            Self::Delegated(t) => Some(t.at),
            Self::Subagent(s) => Some(s.at),
            Self::Action(a) => Some(a.at),
            Self::Separator(at, _) => Some(at.at),
            Self::RunBoundary { at, .. } => *at,
        }
    }
}

pub fn enrich_posted(project: &ProjectState, shown: &mut [Shown]) {
    for row in shown.iter_mut() {
        let Item::Posted(post) = &mut row.item else {
            continue;
        };
        if let Some(id_str) = row.key.rsplit_once("message:").map(|(_, rest)| rest)
            && let Ok(id) = id_str.parse::<x100_core::id::MessageId>()
            && let Some(m) = project.message(id)
        {
            post.text = crate::questions::display(&m.message);
            post.files = m
                .message
                .attachments
                .iter()
                .filter_map(|id| project.file(*id).map(|r| r.file.clone()))
                .collect();
            post.question =
                (m.message.is_builder_question() && m.reply.is_none()).then_some(m.message.id);
            post.answered = m
                .reply
                .filter(|_| m.message.is_builder_question())
                .and_then(|reply| project.message(reply))
                .map(|r| {
                    r.message
                        .body
                        .strip_prefix(crate::questions::FREE_FORM)
                        .unwrap_or(&r.message.body)
                        .to_owned()
                });
        } else if let Some(seq_str) = row.key.rsplit_once("report:").map(|(_, rest)| rest)
            && let Ok(seq_num) = seq_str.parse::<u64>()
        {
            let seq = x100_core::event::Seq(seq_num);
            if let Some(entry) = project.chat().iter().find(|e| e.seq == seq)
                && let x100_core::fold::ChatItem::Report { task, report } = &entry.item
            {
                let card = crate::review::card(
                    project,
                    *task,
                    entry.seq,
                    !matches!(report.outcome, x100_core::task::Outcome::Completed),
                );
                post.by = By::Named(format!(
                    "Project lead report on {} · {}",
                    project
                        .task(*task)
                        .map_or("a task", |t| t.task.title.as_str()),
                    card.words()
                ));
            }
        }
    }
}

pub fn merge_lead_view(
    mut run_rows: Vec<Shown>,
    lead: &View,
    project: &ProjectState,
    older_unread: bool,
) -> Vec<Shown> {
    let mut posts = items(lead);
    enrich_posted(project, &mut posts);
    if older_unread {
        let floor = run_rows.iter().filter_map(|row| row.item.at()).min();
        posts.retain(|post| post.item.at() >= floor);
    }
    posts.sort_by_key(|row| row.item.at());
    let mut entries = run_rows.drain(..).peekable();
    let mut merged = Vec::new();
    for post in posts {
        let builder = matches!(&post.item, Item::Posted(p) if p.builder());
        while entries.peek().is_some_and(|row| {
            let (at, posted) = (row.item.at(), post.item.at());
            if builder { at < posted } else { at <= posted }
        }) {
            merged.push(entries.next().unwrap());
        }
        merged.push(post);
    }
    merged.extend(entries);
    merged
}

pub async fn read_agent_items(
    client: &crate::Client,
    project: x100_core::id::ProjectId,
    agent: x100_core::id::AgentId,
) -> Result<Vec<x100_core::thread::ThreadItem>, crate::ClientError> {
    let listed = client
        .request(x100_proto::ListThreads {
            project,
            agent: Some(agent),
            task: None,
        })
        .await?;
    let mut threads = Vec::new();
    for info in listed.threads {
        let mut rows = Vec::new();
        let mut after = None;
        loop {
            let page = client
                .request(x100_proto::ReadThread {
                    project,
                    thread: x100_core::thread::ThreadAddress::Run(info.key.clone()),
                    after,
                    limit: 500,
                })
                .await?;
            rows.extend(page.slice.rows);
            if !page.slice.more {
                break;
            }
            after = page.slice.cursor;
        }
        threads.push(rows);
    }
    Ok(in_thread_order(threads))
}

fn in_thread_order(
    threads: Vec<Vec<x100_core::thread::ThreadItem>>,
) -> Vec<x100_core::thread::ThreadItem> {
    let mut threads: Vec<_> = threads
        .into_iter()
        .map(std::collections::VecDeque::from)
        .collect();
    let mut rows = Vec::new();
    while let Some(next) = threads
        .iter_mut()
        .filter(|t| !t.is_empty())
        .min_by_key(|t| t[0].at)
    {
        rows.extend(next.pop_front());
    }
    rows
}

pub async fn read_run(
    client: &crate::Client,
    project: x100_core::id::ProjectId,
    thread: &ThreadKey,
) -> Result<View, crate::ClientError> {
    let mut view = View::default();
    let mut after = Default::default();
    loop {
        let page = client
            .request(x100_proto::ReadThread {
                project,
                thread: x100_core::thread::ThreadAddress::Run(thread.clone()),
                after,
                limit: 128,
            })
            .await?;
        for row in page.slice.rows {
            view.push(row);
        }
        if !page.slice.more {
            return Ok(view);
        }
        after = page.slice.cursor;
    }
}

pub fn run_items(project: &ProjectState, info: &ThreadInfo, view: &View) -> Vec<Shown> {
    let mut title = match project
        .lease(Lease::first(info.key.run))
        .map(|d| &d.grant.why)
    {
        Some(LeaseStart::Wake) => "Woken by its inbox".into(),
        Some(LeaseStart::Handoff(_)) => "Connection handoff".into(),
        Some(LeaseStart::Resumed { .. }) => "Session resumed".into(),
        _ => run_title(project, info),
    };
    if let Some(at) = info.started {
        title.push_str(" · ");
        title.push_str(&words::moment(at));
    }
    let mut rows = vec![Shown {
        key: format!("{}:boundary", info.key),
        item: Item::RunBoundary {
            at: info.started,
            title,
        },
    }];
    let mut own = items(view);
    enrich_posted(project, &mut own);
    rows.extend(own.into_iter().map(|mut row| {
        row.key = format!("{}:{}", info.key, row.key);
        row
    }));
    rows
}

pub fn items(view: &View) -> Vec<Shown> {
    let mut out: Vec<Shown> = Vec::new();
    let mut thoughts = 0usize;
    for block in &view.blocks {
        match block {
            Block::Tool(t) if t.spawns() => {
                if view.subagent_of(&t.call).is_none() {
                    out.push(Shown {
                        key: format!("delegated:{}", t.call),
                        item: Item::Delegated(t.clone()),
                    });
                }
            }
            Block::Tool(t) => work(
                &mut out,
                Part::Call {
                    tool: t.clone(),
                    outcome: None,
                },
            ),
            Block::Thinking(at, text) => {
                thoughts += 1;
                work(
                    &mut out,
                    Part::Thinking {
                        at: at.at,
                        n: thoughts,
                        text: text.clone(),
                    },
                );
            }
            Block::Action(a) if notable(a) => out.push(Shown {
                key: format!("action:{}", a.action),
                item: Item::Action(a.clone()),
            }),
            Block::Action(a) if a.brief.text.starts_with("env_http ") => work(
                &mut out,
                Part::Call {
                    tool: http_call(a),
                    outcome: None,
                },
            ),
            Block::Action(a) => work(&mut out, Part::Outcome(a.clone())),
            Block::Pack(at, text) => out.push(Shown {
                key: format!("pack:{}", at.at.as_millis()),
                item: Item::Pack(at.at, text.chars().count()),
            }),
            Block::Input(at, _, text, _) => out.push(Shown {
                key: format!("input:{}:{}", at.at.as_millis(), out.len()),
                item: Item::Input {
                    at: at.at,
                    text: text.clone(),
                },
            }),
            Block::Text(at, text) => out.push(Shown {
                key: format!("text:{}:{}", at.at.as_millis(), out.len()),
                item: Item::Message {
                    at: at.at,
                    text: text.clone(),
                },
            }),
            Block::Subagent(s) => out.push(Shown {
                key: format!("subagent:{}", s.call),
                item: Item::Subagent(s.clone()),
            }),
            Block::Compaction(at, detail) => {
                out.push(separator(
                    at,
                    Separator::Compaction(detail.clone()),
                    out.len(),
                ));
            }
            Block::Warning(at, text) => {
                out.push(separator(at, Separator::Warning(text.clone()), out.len()));
            }
            Block::Error(at, text) => {
                out.push(separator(at, Separator::Error(text.clone()), out.len()));
            }
            Block::CaptureGap(at, why) => {
                out.push(separator(at, Separator::CaptureGap(why.clone()), out.len()));
            }
            Block::TurnStarted(_) | Block::TurnEnded(_, TurnEnd::Completed) => {}
            Block::TurnEnded(at, TurnEnd::Failed { detail }) => {
                out.push(separator(
                    at,
                    Separator::TurnFailed(detail.clone()),
                    out.len(),
                ));
            }
            Block::TurnEnded(at, TurnEnd::Interrupted) => {
                out.push(separator(at, Separator::TurnInterrupted, out.len()));
            }
            Block::ConnectionStarted(at, from, model) => out.push(separator(
                at,
                Separator::ConnectionStarted {
                    first: from.is_none(),
                    model: model.clone(),
                },
                out.len(),
            )),
            Block::ModelChanged(at, model, effort) => out.push(separator(
                at,
                Separator::ModelChanged {
                    model: model.clone(),
                    effort: *effort,
                },
                out.len(),
            )),
            Block::LeadMessage {
                at,
                message,
                route,
                text,
                ..
            } => {
                let by = match route {
                    x100_core::message::Route::BuilderToLead
                    | x100_core::message::Route::BuilderToAgent { .. } => By::Builder,
                    x100_core::message::Route::LeadToBuilder => By::Thread,
                    _ => By::Named("x100".into()),
                };
                out.push(Shown {
                    key: format!("message:{message}"),
                    item: Item::Posted(Posted {
                        by,
                        at: *at,
                        text: text.clone(),
                        files: Vec::new(),
                        question: None,
                        answered: None,
                    }),
                });
            }
            Block::LeadReport {
                at,
                task,
                seq,
                summary,
                ..
            } => out.push(Shown {
                key: format!("report:{}", seq.0),
                item: Item::Posted(Posted {
                    by: By::Named(format!("Project lead report on {task}")),
                    at: *at,
                    text: summary.clone(),
                    files: Vec::new(),
                    question: None,
                    answered: None,
                }),
            }),
            Block::CannotSee {
                at,
                task,
                run,
                what,
            } => out.push(Shown {
                key: format!("cannot_see:{run}:{}", at.as_millis()),
                item: Item::Posted(Posted {
                    by: By::Named(format!("Review run of {task}, which cannot see the work")),
                    at: *at,
                    text: what.clone(),
                    files: Vec::new(),
                    question: None,
                    answered: None,
                }),
            }),
            Block::Post {
                at,
                author,
                comment,
                text,
                ..
            } => out.push(Shown {
                key: format!("comment:{comment}"),
                item: Item::Posted(Posted {
                    by: By::Named(author.clone()),
                    at: *at,
                    text: text.clone(),
                    files: Vec::new(),
                    question: None,
                    answered: None,
                }),
            }),
        }
    }
    for row in &mut out {
        if let Item::Group(g) = &mut row.item {
            g.attach_outcomes();
        }
    }
    out
}

fn work(out: &mut Vec<Shown>, part: Part) {
    if let Some(Shown {
        item: Item::Group(g),
        ..
    }) = out.last_mut()
    {
        g.parts.push(part);
        return;
    }
    out.push(Shown {
        key: format!("work:{}", part.key()),
        item: Item::Group(Group { parts: vec![part] }),
    });
}

fn http_call(a: &ActionBlock) -> Tool {
    let evidence = a.steps.iter().rev().find_map(|(_, step)| match step {
        Step::EnvironmentHttp(e) => Some(e.as_ref()),
        _ => None,
    });
    let input = evidence
        .and_then(|e| e.request.as_ref())
        .and_then(|request| serde_json::to_value(request).ok())
        .unwrap_or_else(|| serde_json::json!({"operation_id": a.action}));
    let result = evidence.map(|e| {
        (
            serde_json::to_string_pretty(e).expect("HTTP evidence serializes"),
            e.status != x100_core::environment::http::HttpStatus::Answered,
        )
    });
    Tool {
        at: a.at,
        turn: None,
        call: a.action.to_string(),
        name: "env_http".into(),
        input,
        live: if result.is_none() {
            step_words(a.standing())
        } else {
            String::new()
        },
        result,
    }
}

fn separator(at: &Stamp, what: Separator, n: usize) -> Shown {
    Shown {
        key: format!("separator:{n}"),
        item: Item::Separator(at.clone(), what),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubState {
    Working,
    Done,
    Failed,
    Unfinished,
}

impl SubState {
    pub fn word(self) -> &'static str {
        match self {
            SubState::Working => "Working",
            SubState::Done => "Done",
            SubState::Failed => "Failed",
            SubState::Unfinished => "Unfinished",
        }
    }
}

pub fn sub_state(s: &Subagent, parent_live: bool) -> SubState {
    match &s.ended {
        Some((_, SubEnd::Completed { .. })) => SubState::Done,
        Some((_, SubEnd::Failed { .. })) => SubState::Failed,
        None if parent_live => SubState::Working,
        None => SubState::Unfinished,
    }
}

pub fn sub_title(s: &Subagent) -> String {
    s.description
        .as_deref()
        .map(|d| one_line(d, 120))
        .filter(|d| !d.is_empty())
        .or_else(|| s.kind.clone())
        .unwrap_or_else(|| "Subagent".into())
}

pub fn sub_elapsed(s: &Subagent, now: Timestamp) -> String {
    let to = s.ended.as_ref().map_or(now, |(at, _)| *at);
    let ms = to.as_millis().saturating_sub(s.at.as_millis());
    words::duration(Duration::from_millis(ms))
}

pub fn partial_words(why: &[Partial]) -> String {
    why.iter()
        .map(|p| match p {
            Partial::SummaryOnly => "only its summary was captured".to_owned(),
            Partial::Unattributed => "its call could not be told, so its work is kept apart".into(),
            Partial::Gap { detail } => format!("a gap: {detail}"),
        })
        .collect::<Vec<_>>()
        .join("; ")
}

pub fn step_words(s: &Step) -> String {
    match s {
        Step::Proposed => "proposed".into(),
        Step::Classified { risk, .. } => format!("rated {}", words::risk(*risk)),
        Step::Allowed => "allowed".into(),
        Step::Held => "held for you".into(),
        Step::Approved => "approved".into(),
        Step::Denied => "denied".into(),
        Step::CarriedOut => "carried out".into(),
        Step::EnvironmentHttp(e) => format!("HTTP operation {} · {:?}", e.operation_id, e.status),
        Step::Failed { error } => format!("failed: {}", one_line(error, 120)),
    }
}

pub fn action_line(a: &ActionBlock) -> String {
    let text = one_line(&a.brief.text, 160);
    let what = if text.starts_with(a.brief.kind.as_str()) {
        text
    } else {
        format!("{} {text}", a.brief.kind)
    };
    format!("x100 · {what} · {}", step_words(a.standing()))
}

pub fn live(info: &ThreadInfo) -> bool {
    matches!(info.state, ThreadState::Running | ThreadState::Idle)
}

pub struct Runs {
    pub active: Vec<ThreadInfo>,
    pub earlier: Vec<ThreadInfo>,
}

pub fn runs(threads: &[ThreadInfo]) -> Runs {
    let mut active: Vec<ThreadInfo> = Vec::new();
    let mut earlier: Vec<ThreadInfo> = Vec::new();
    for t in threads.iter().filter(|t| !t.key.is_child()) {
        if live(t) {
            active.push(t.clone());
        } else {
            earlier.push(t.clone());
        }
    }
    active.sort_by_key(|t| (t.started, t.key.run));
    earlier.sort_by_key(|t| std::cmp::Reverse((t.started, t.key.run)));
    Runs { active, earlier }
}

impl Runs {
    pub fn current(&self) -> Option<&ThreadInfo> {
        self.active.last().or_else(|| self.earlier.first())
    }

    pub fn find(&self, key: &ThreadKey) -> Option<&ThreadInfo> {
        self.active
            .iter()
            .chain(&self.earlier)
            .find(|t| &t.key == key)
    }
}

pub fn run_state(info: &ThreadInfo) -> &'static str {
    match info.state {
        ThreadState::Running => "running",
        ThreadState::Idle => "waiting",
        ThreadState::Ended => "ended",
        ThreadState::Failed => "failed",
        ThreadState::Unknown => "ended",
    }
}

pub fn is_work(p: &ProjectState, key: &ThreadKey) -> bool {
    p.run(key.run)
        .is_none_or(|r| matches!(r.run.purpose, RunPurpose::Work | RunPurpose::Lead))
}

pub fn number(p: &ProjectState, key: &ThreadKey, all: &[ThreadInfo]) -> usize {
    let held = p
        .agent(key.agent)
        .and_then(|a| {
            let mut runs: Vec<RunId> = Vec::new();
            for l in &a.leases {
                let work = p
                    .run(l.run)
                    .is_some_and(|r| matches!(r.run.purpose, RunPurpose::Work | RunPurpose::Lead));
                if work && !runs.contains(&l.run) {
                    runs.push(l.run);
                }
            }
            runs.iter().position(|r| *r == key.run)
        })
        .map(|i| i + 1);
    held.unwrap_or_else(|| {
        let mut runs: Vec<&ThreadInfo> = all.iter().filter(|t| !t.key.is_child()).collect();
        runs.sort_by_key(|t| (t.started, t.key.run));
        runs.iter()
            .position(|t| t.key.run == key.run)
            .map_or(0, |i| i + 1)
    })
}

pub(crate) fn run_title(p: &ProjectState, info: &ThreadInfo) -> String {
    if let Some(task) = info.task.and_then(|t| p.task(t)) {
        return one_line(&task.task.title, 80);
    }
    match p.lease(Lease::first(info.key.run)).map(|d| &d.grant.why) {
        Some(LeaseStart::NewTask { task }) => p
            .task(*task)
            .map_or_else(|| "A new task".into(), |t| one_line(&t.task.title, 80)),
        Some(LeaseStart::Wake) => "Woken by its inbox".into(),
        Some(LeaseStart::Handoff(_)) => "Carrying on the work".into(),
        Some(LeaseStart::Resumed { .. }) => "Resuming its session".into(),
        Some(LeaseStart::Continued { .. }) => "Continuing an earlier run".into(),
        None => "An earlier run".into(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    pub title: String,
    pub meta: String,
}

pub fn header(p: &ProjectState, d: &DaemonState, info: &ThreadInfo) -> Header {
    if info.key.is_child() {
        return Header {
            title: info
                .description
                .as_deref()
                .map(|t| one_line(t, 120))
                .or_else(|| info.kind.clone())
                .unwrap_or_else(|| "Subagent".into()),
            meta: [
                Some(words::project_name(Some(p))),
                info.kind.clone(),
                info.model.clone(),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" \u{b7} "),
        };
    }
    let mut parts = vec![words::project_name(Some(p))];
    if let Some(record) = p
        .run(info.key.run)
        .and_then(|r| r.latest())
        .and_then(|l| p.lease(l))
    {
        parts.push(words::machine(d, record.grant.machine));
    }
    let branch = info.task.and_then(|task| {
        p.task_branches(task)
            .find(|b| b.worker == info.key.agent)
            .map(|b| b.name.clone())
    });
    parts.extend(branch);
    let harness = info.harness.map(|h| words::harness(d, h));
    let ran = model_line(info, harness);
    if !ran.is_empty() {
        parts.push(ran);
    }
    Header {
        title: run_title(p, info),
        meta: parts.join(" \u{b7} "),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Foot {
    pub waiting: Option<String>,
    pub active: usize,
    pub total: usize,
    pub partial: Option<String>,
}

impl Foot {
    pub fn count(&self) -> String {
        format!("{}/{}", self.active, self.total)
    }
}

pub fn foot(info: &ThreadInfo, view: &View) -> Foot {
    let live = live(info);
    let subs: Vec<&Subagent> = view
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Subagent(s) => Some(s),
            _ => None,
        })
        .collect();
    let going = subs
        .iter()
        .filter(|s| sub_state(s, live) == SubState::Working)
        .count();
    let waiting = match (info.state, info.key.is_child()) {
        (ThreadState::Running | ThreadState::Idle, _) if going == 1 => {
            Some("Waiting on a subagent".to_owned())
        }
        (ThreadState::Running | ThreadState::Idle, _) if going > 1 => {
            Some(format!("Waiting on {going} subagents"))
        }
        (ThreadState::Running, _) => Some("Working".to_owned()),
        (ThreadState::Idle, _) => Some("Waiting for its next turn".to_owned()),
        (ThreadState::Failed, _) => Some("Failed".to_owned()),
        (ThreadState::Ended | ThreadState::Unknown, _) => Some("Ended".to_owned()),
    };
    let partial = match &info.capture {
        Capture::Partial { why } => Some(partial_words(why)),
        Capture::Whole => None,
    };
    Foot {
        waiting,
        active: usize::from(live) + going,
        total: 1 + subs.len(),
        partial,
    }
}

pub(crate) fn model_line(info: &ThreadInfo, harness: Option<String>) -> String {
    let mut parts: Vec<String> = Vec::new();
    match (harness, &info.model) {
        (Some(h), Some(m)) => parts.push(format!("{h} · {m}")),
        (Some(h), None) => parts.push(h),
        (None, Some(m)) => parts.push(m.clone()),
        (None, None) => {}
    }
    if let Some(e) = info.effort {
        parts.push(words::effort(e).to_lowercase());
    }
    parts.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use x100_core::thread::{Capture, ItemBody, Pos, ThreadItem, ThreadKind, Visibility};
    use x100_core::time::Timestamp;

    fn view(items: Vec<ItemBody>) -> View {
        let mut v = View::default();
        for (i, body) in items.into_iter().enumerate() {
            let at = Timestamp::from_millis(1_000 + i as u64);
            v.push(ThreadItem {
                thread: "run:test".into(),
                position: Pos(i as u64 + 1),
                thread_kind: ThreadKind::Run,
                run_id: None,
                task_id: None,
                agent_id: None,
                lease: None,
                parent_call: None,
                turn: Some(1),
                author: "agent".into(),
                at,
                visibility: Visibility::RunPrivate,
                item_id: format!("i-{i}"),
                streaming: false,
                read_state: None,
                body,
            });
        }
        v
    }

    fn row(thread: &str, position: u64, at: u64) -> ThreadItem {
        ThreadItem {
            thread: thread.into(),
            position: Pos(position),
            thread_kind: ThreadKind::Run,
            run_id: None,
            task_id: None,
            agent_id: None,
            lease: None,
            parent_call: None,
            turn: Some(1),
            author: "agent".into(),
            at: Timestamp::from_millis(at),
            visibility: Visibility::RunPrivate,
            item_id: format!("{thread}-{position}"),
            streaming: false,
            read_state: None,
            body: ItemBody::Text {
                text: format!("{thread} {position}"),
            },
        }
    }

    #[test]
    fn an_agents_rows_keep_each_threads_order_when_the_clock_steps_back() {
        let a = vec![
            row("a", 1, 10_000),
            row("a", 2, 20_000),
            row("a", 3, 19_000),
        ];
        let b = vec![row("b", 1, 15_000), row("b", 2, 14_500)];
        let order: Vec<_> = in_thread_order(vec![a, b])
            .into_iter()
            .map(|r| (r.thread, r.position.0))
            .collect();
        assert_eq!(
            order,
            [("a", 1), ("b", 1), ("b", 2), ("a", 2), ("a", 3)].map(|(t, p)| (t.to_string(), p))
        );
    }

    fn call(id: &str, name: &str, input: Value) -> ItemBody {
        ItemBody::ToolCall {
            call: id.into(),
            name: name.into(),
            input,
        }
    }

    fn result(id: &str) -> ItemBody {
        ItemBody::ToolResult {
            call: id.into(),
            output: "ok".into(),
            is_error: false,
        }
    }

    #[test]
    fn work_between_messages_folds_into_one_summary_row_and_a_message_breaks_it() {
        let v = view(vec![
            ItemBody::Text {
                text: "Starting.".into(),
            },
            call(
                "a",
                "Edit",
                serde_json::json!({"file_path": "/w/a.rs", "old_string": "x"}),
            ),
            result("a"),
            call(
                "b",
                "Edit",
                serde_json::json!({"file_path": "/w/a.rs", "old_string": "y"}),
            ),
            result("b"),
            call("c", "Bash", serde_json::json!({"command": "cargo test"})),
            result("c"),
            ItemBody::Text {
                text: "Done.".into(),
            },
            call("d", "Bash", serde_json::json!({"command": "git status"})),
            call("e", "Bash", serde_json::json!({"command": "git diff"})),
        ]);
        let shown = items(&v);
        let kinds: Vec<&str> = shown
            .iter()
            .map(|s| match &s.item {
                Item::Message { .. } => "message",
                Item::Group(_) => "work",
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, ["message", "work", "message", "work"]);
        let summaries: Vec<String> = shown
            .iter()
            .filter_map(|s| match &s.item {
                Item::Group(g) => Some(g.summary()),
                _ => None,
            })
            .collect();
        assert_eq!(
            summaries,
            ["Changed 1 file and ran 1 command", "Ran 2 commands"]
        );
        assert!(matches!(&shown[3].item, Item::Group(g) if g.running()));
    }

    #[test]
    fn a_call_is_one_line_of_what_it_ran_or_touched() {
        let tool = |name: &str, input: Value| Tool {
            at: Timestamp::from_millis(0),
            turn: None,
            call: "t".into(),
            name: name.into(),
            input,
            live: String::new(),
            result: None,
        };
        assert_eq!(
            call_line(&tool(
                "Bash",
                serde_json::json!({"command": "cat >> notes.md <<'EOF'\nhello\nEOF"})
            )),
            "cat >> notes.md <<'EOF' hello EOF"
        );
        assert_eq!(
            call_line(&tool(
                "shell",
                serde_json::json!({"command": ["bash", "-lc", "cargo build"]})
            )),
            "cargo build"
        );
        assert_eq!(
            call_line(&tool("Read", serde_json::json!({"file_path": "/w/a.rs"}))),
            "Read /w/a.rs"
        );
        assert_eq!(
            call_line(&tool(
                "mcp__x100__post",
                serde_json::json!({"to": "tsk_1", "text": "b"})
            )),
            "post tsk_1"
        );
    }

    #[test]
    fn a_spawning_call_is_the_subagent_card_and_a_call_with_no_child_is_a_delegated_row() {
        let v = view(vec![
            call(
                "toolu_a",
                "Agent",
                serde_json::json!({"description": "look"}),
            ),
            ItemBody::SubagentStart {
                call: "toolu_a".into(),
                child_run: None,
                kind: Some("Explore".into()),
                description: Some("look".into()),
                model: None,
                agent: None,
            },
            call(
                "toolu_b",
                "Task",
                serde_json::json!({"description": "summary only"}),
            ),
            result("toolu_b"),
        ]);
        let shown = items(&v);
        assert_eq!(shown.len(), 2, "{shown:#?}");
        assert!(matches!(&shown[0].item, Item::Subagent(s) if s.call == "toolu_a"));
        assert!(matches!(&shown[1].item, Item::Delegated(t) if t.call == "toolu_b"));
    }

    #[test]
    fn a_thought_shows_its_first_line() {
        assert_eq!(
            first_line("\n  **Checking the schema**\nThen the rest."),
            "Checking the schema"
        );
    }

    fn info(run: u128, state: ThreadState, started: u64) -> ThreadInfo {
        ThreadInfo {
            key: ThreadKey::run(
                x100_core::id::AgentId::from_u128(1),
                x100_core::id::RunId::from_u128(run),
            ),
            run: None,
            task: None,
            harness: None,
            model: None,
            effort: None,
            started: Some(Timestamp::from_millis(started)),
            ended: None,
            state,
            how: None,
            entries: 0,
            capture: Capture::Whole,
            kind: None,
            description: None,
            terminal: false,
        }
    }

    #[test]
    fn a_run_whose_connection_the_state_no_longer_holds_is_numbered_among_the_runs_listed() {
        let f = x100_core::testing::fernleaf();
        let p = ProjectState::fold(&f.log).expect("the log folds");
        let mut all = [
            info(0x9002, ThreadState::Ended, 30),
            info(0x9001, ThreadState::Ended, 10),
            info(0x9003, ThreadState::Running, 20),
        ];
        for t in &mut all {
            t.key.agent = f.research;
        }
        let number = |run: u128| {
            let key = ThreadKey::run(f.research, x100_core::id::RunId::from_u128(run));
            super::number(&p, &key, &all)
        };
        assert_eq!([number(0x9001), number(0x9003), number(0x9002)], [1, 2, 3]);
    }

    #[test]
    fn the_runs_going_come_first_in_the_order_they_started_and_the_newest_going_is_current() {
        let all = [
            info(1, ThreadState::Ended, 10),
            info(2, ThreadState::Running, 30),
            info(3, ThreadState::Idle, 20),
            info(4, ThreadState::Failed, 40),
        ];
        let runs = runs(&all);
        let ids = |v: &[ThreadInfo]| v.iter().map(|t| t.key.run).collect::<Vec<_>>();
        assert_eq!(
            ids(&runs.active),
            [
                x100_core::id::RunId::from_u128(3),
                x100_core::id::RunId::from_u128(2)
            ]
        );
        assert_eq!(
            ids(&runs.earlier),
            [
                x100_core::id::RunId::from_u128(4),
                x100_core::id::RunId::from_u128(1)
            ]
        );
        assert_eq!(
            runs.current().map(|t| t.key.run),
            Some(x100_core::id::RunId::from_u128(2))
        );
        let none = super::runs(&[
            info(1, ThreadState::Ended, 10),
            info(4, ThreadState::Failed, 40),
        ]);
        assert_eq!(
            none.current().map(|t| t.key.run),
            Some(x100_core::id::RunId::from_u128(4))
        );
    }

    #[test]
    fn the_foot_says_what_a_live_thread_waits_on_and_counts_the_agents_in_it() {
        let v = view(vec![
            ItemBody::SubagentStart {
                call: "a".into(),
                child_run: None,
                kind: None,
                description: Some("one".into()),
                model: None,
                agent: None,
            },
            ItemBody::SubagentStart {
                call: "b".into(),
                child_run: None,
                kind: None,
                description: Some("two".into()),
                model: None,
                agent: None,
            },
            ItemBody::SubagentEnd {
                call: "b".into(),
                how: SubEnd::Completed { summary: None },
            },
        ]);
        let live = foot(&info(1, ThreadState::Running, 0), &v);
        assert_eq!(live.waiting.as_deref(), Some("Waiting on a subagent"));
        assert_eq!(live.count(), "2/3");
        let over = foot(&info(1, ThreadState::Ended, 0), &v);
        assert_eq!(over.waiting.as_deref(), Some("Ended"));
        assert_eq!(over.count(), "0/3");
        let sub = v.subagent_of("a").unwrap();
        assert_eq!(sub_state(sub, true), SubState::Working);
        assert_eq!(sub_state(sub, false), SubState::Unfinished);
    }
}

#[cfg(test)]
mod view_tests;

#[cfg(test)]
mod post_order_tests {
    use super::*;

    fn first_message() -> (ProjectState, View, Timestamp, String) {
        let project = ProjectState::fold(&x100_core::testing::fernleaf().log).unwrap();
        let m = project
            .messages()
            .find(|m| m.message.route == x100_core::message::Route::BuilderToLead)
            .expect("the builder wrote to the project lead");
        let mut lead = View::default();
        lead.push(x100_core::thread::ThreadItem {
            position: x100_core::thread::Pos(1),
            thread: "lead".into(),
            thread_kind: x100_core::thread::ThreadKind::Lead,
            item_id: format!("message:{}", m.message.id),
            run_id: None,
            lease: None,
            parent_call: None,
            agent_id: None,
            task_id: None,
            turn: None,
            author: "builder".into(),
            at: m.at,
            visibility: x100_core::thread::Visibility::Shared,
            streaming: false,
            read_state: None,
            body: x100_core::thread::ItemBody::LeadMessage {
                message: m.message.id,
                route: m.message.route,
                text: m.message.body.clone(),
                attachments: m.message.attachments.clone(),
                in_reply_to: m.message.in_reply_to,
                question: m.message.question.clone(),
            },
        });
        let text = crate::questions::display(&m.message);
        let at = m.at;
        (project, lead, at, format!("You: {text}"))
    }

    fn said(at: Timestamp, text: &str) -> Shown {
        Shown {
            key: format!("run:{text}"),
            item: Item::Message {
                at,
                text: text.into(),
            },
        }
    }

    fn order(rows: &[Shown]) -> Vec<String> {
        rows.iter()
            .map(|row| match &row.item {
                Item::Posted(post) if post.builder() => format!("You: {}", post.text),
                Item::Posted(post) => post.text.clone(),
                Item::Message { text, .. } => text.clone(),
                _ => String::new(),
            })
            .collect()
    }

    #[test]
    fn what_the_builder_said_is_before_what_it_set_off_in_the_same_millisecond() {
        let (project, lead, at, you) = first_message();
        let rows = merge_lead_view(
            vec![said(at, "the turn it set off")],
            &lead,
            &project,
            false,
        );
        let order = order(&rows);
        let you = order.iter().position(|l| *l == you).unwrap();
        let turn = order
            .iter()
            .position(|l| l == "the turn it set off")
            .unwrap();
        assert!(you < turn, "{order:?}");
    }

    #[test]
    fn messages_from_before_the_rows_read_wait_while_earlier_runs_are_unread() {
        let (project, lead, at, you) = first_message();
        let later = Timestamp::from_millis(at.as_millis() + 1_000);
        let rows = vec![said(later, "a later run")];
        let held = merge_lead_view(rows.clone(), &lead, &project, true);
        assert!(!order(&held).contains(&you), "{:?}", order(&held));
        let all = merge_lead_view(rows, &lead, &project, false);
        assert!(order(&all).contains(&you));
    }
}
