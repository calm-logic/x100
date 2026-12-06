//! A thread as a builder reads it: the shared shape of the app's and the terminal's thread views.
//!
//! **Decided by the owner, 2026-12-03:** an agent's work is shown as a thread, in the manner of a
//! T3 Code thread. The assistant's words are plain blocks; the work between them folds into one
//! summary row ("Changed 1 file and ran 1 command"), collapsed until opened, with a row for each
//! call inside; thinking is a row of its own showing its first line; a subagent is a card that
//! opens its own thread; what x100 did about an action stands where it happened; a turn or a
//! driver changing is a thin separator. The foot says what the thread waits on.
//!
//! [`items`] turns the rows' assembled [`View`] into those items, and the rest words them, so the
//! two interfaces say the same things and only draw them differently.

use std::time::Duration;

use serde_json::Value;
use x100_core::driver::{Purpose, StartReason};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::thread::{
    ActionBlock, Block, Capture, Stamp, Step, Subagent, ThreadInfo, ThreadKey, ThreadState, Tool,
    View,
};
use x100_core::time::Timestamp;
use x100_core::transcript::{Partial, SubEnd, TurnEnd};

use crate::words;

/// One thing a thread shows, with a key that stays the same as the thread grows, so a reader's
/// opened rows stay opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub key: String,
    pub item: Item,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    /// What reached the driver for a turn: a message, a wake, a task.
    Input {
        at: Timestamp,
        text: String,
    },
    /// The assistant's words, in full width, with no bubble.
    Message {
        at: Timestamp,
        text: String,
    },
    /// What the harness shows of its reasoning. Collapsed to its first line.
    Thinking {
        at: Timestamp,
        text: String,
    },
    /// Calls with nothing between them, folded.
    Work(Work),
    /// A call that starts a subagent whose own thread was not captured. The result is all there is.
    Delegated(Tool),
    /// A subagent, whose thread opens from here.
    Subagent(Subagent),
    /// What x100 did about an action of the driver's.
    Action(ActionBlock),
    RunBoundary {
        at: Option<Timestamp>,
        title: String,
    },
    Posted(Posted),
    /// A turn or a driver changing.
    Separator(Stamp, Separator),
    /// The start pack the driver began from.
    Pack(Timestamp, usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Separator {
    TurnStarted,
    TurnEnded(TurnEnd),
    DriverChanged { first: bool },
}

impl Separator {
    pub fn words(&self, turn: Option<u32>) -> String {
        let n = turn.map_or(String::new(), |n| format!(" {n}"));
        match self {
            Separator::TurnStarted => format!("Turn{n} started"),
            Separator::TurnEnded(TurnEnd::Completed) => format!("Turn{n} ended"),
            Separator::TurnEnded(TurnEnd::Failed { detail }) => {
                format!("Turn{n} failed: {}", one_line(detail, 160))
            }
            Separator::TurnEnded(TurnEnd::Interrupted) => format!("Turn{n} interrupted"),
            Separator::DriverChanged { first: true } => "The agent's first driver".into(),
            Separator::DriverChanged { first: false } => "A new driver took over".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Work {
    pub tools: Vec<Tool>,
}

/// What a call is, for the summary row's words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Change,
    Command,
    Read,
    Search,
    Other,
}

/// The tools the harnesses name for each kind of call. A name that is none of them is `Other`.
pub fn kind(tool: &str) -> Kind {
    let tool = tool.rsplit("__").next().unwrap_or(tool);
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

impl Work {
    pub fn running(&self) -> bool {
        self.tools.iter().any(|t| t.result.is_none())
    }

    pub fn errors(&self) -> usize {
        self.tools
            .iter()
            .filter(|t| matches!(t.result, Some((_, true))))
            .count()
    }

    /// "Changed 1 file and ran 1 command", "Ran 2 commands", "Read a file".
    pub fn summary(&self) -> String {
        let count = |k: Kind| self.tools.iter().filter(|t| kind(&t.name) == k).count();
        let (files, commands, reads, searches, others) = (
            // A file changed more than once is still a file changed once.
            self.changed_files(),
            count(Kind::Command),
            count(Kind::Read),
            count(Kind::Search),
            count(Kind::Other),
        );
        let mut parts: Vec<String> = Vec::new();
        let plural = |n: usize, one: &str, many: &str| {
            if n == 1 {
                format!("1 {one}")
            } else {
                format!("{n} {many}")
            }
        };
        let changed = parts_of(&[
            (files, "Changed", plural(files, "file", "files")),
            (commands, "ran", plural(commands, "command", "commands")),
            (reads, "read", plural(reads, "file", "files")),
            (searches, "searched", plural(searches, "time", "times")),
            (others, "used", plural(others, "tool", "tools")),
        ]);
        parts.extend(changed);
        join_and(&parts)
    }

    fn changed_files(&self) -> usize {
        let mut paths: Vec<String> = Vec::new();
        let mut unnamed = 0;
        for t in &self.tools {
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
}

/// `(n, verb, "n things")` for each that is not zero, each verb in lower case after the first.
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

/// The path a file tool's input names.
fn path_of(input: &Value) -> Option<String> {
    for key in ["file_path", "path", "filePath", "filename", "file"] {
        if let Some(p) = input.get(key).and_then(Value::as_str) {
            return Some(p.to_owned());
        }
    }
    None
}

/// The command a shell tool's input holds: a string, or an argument vector as Codex writes it,
/// where `bash -lc <script>` is the script.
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

/// A call on one line: a command is itself, a file tool is its name and path, anything else its
/// name and its first argument that says something.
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
    // A daemon tool's input is a nested object, and its JSON in full would fill the line with ids.
    if let Some(v) = telling(&t.input) {
        return format!("{short} {}", one_line(v, 300));
    }
    match &t.input {
        Value::Null => short.to_owned(),
        Value::Object(o) if o.is_empty() => short.to_owned(),
        other => format!("{short} {}", one_line(&other.to_string(), 300)),
    }
}

/// The fields that say what a call is about, most telling first.
const TELLING: [&str; 8] = [
    "command", "path", "summary", "title", "note", "body", "error", "message",
];

/// The first telling string field anywhere in `value`.
fn telling(value: &Value) -> Option<&str> {
    let Value::Object(map) = value else {
        return None;
    };
    TELLING
        .iter()
        .find_map(|key| map.get(*key)?.as_str())
        .or_else(|| map.values().find_map(telling))
}

/// The call's input as a reader opens it: the command or the arguments as they were.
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

/// The call's output so far, or its result, with whether the call failed.
pub fn call_output(t: &Tool) -> Option<(&str, bool)> {
    match &t.result {
        Some((text, error)) => Some((text.as_str(), *error)),
        None if !t.live.is_empty() => Some((t.live.as_str(), false)),
        None => None,
    }
}

/// A line of text cut to `max` characters, its breaks gone.
pub fn one_line(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &flat[..i]),
        None => flat,
    }
}

/// Text cut to `max` characters, line breaks kept, with its length said when it was cut.
pub fn clip_chars(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((i, _)) => format!("{}\n… [{} characters]", &text[..i], text.chars().count()),
        None => text.to_owned(),
    }
}

/// The first line of a thought that says something, as its collapsed row shows it.
pub fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|l| one_line(l.trim_matches(['*', '#', '_', ' ']), 200))
        .unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Posted {
    pub author: String,
    pub at: Timestamp,
    pub text: String,
    pub files: Vec<x100_core::file::FileRef>,
    pub question: Option<x100_core::id::MessageId>,
    pub answered: bool,
}

impl Item {
    fn timestamp(&self) -> Option<Timestamp> {
        match self {
            Self::Input { at, .. }
            | Self::Thinking { at, .. }
            | Self::Message { at, .. }
            | Self::Pack(at, _) => Some(*at),
            Self::Posted(msg) => Some(msg.at),
            Self::Work(w) => w.tools.first().map(|t| t.at),
            Self::Delegated(t) => Some(t.at),
            Self::Subagent(s) => Some(s.at),
            Self::Action(a) => Some(a.at),
            Self::Separator(at, _) => Some(at.at),
            Self::RunBoundary { at, .. } => *at,
        }
    }
}

/// Inserts messages at the point they were posted, including messages waiting for a first turn.
pub fn with_posts(
    items: Vec<Shown>,
    project: &ProjectState,
    agent: x100_core::id::AgentId,
    chief_chat: bool,
) -> Vec<Shown> {
    with_posts_from(items, project, agent, chief_chat, false)
}

/// The same, for a thread whose earlier runs may not have been read yet: while some are not,
/// the messages from before the first row held are left out, so none shows above the runs it
/// belongs to.
pub fn with_posts_from(
    mut items: Vec<Shown>,
    project: &ProjectState,
    agent: x100_core::id::AgentId,
    chief_chat: bool,
    older_unread: bool,
) -> Vec<Shown> {
    use x100_core::fold::ChatItem;
    use x100_core::message::Route;
    let mut posts = Vec::new();
    let message = |m: &x100_core::fold::MessageRecord, author: &str| Shown {
        key: format!("message:{}", m.message.id),
        item: Item::Posted(Posted {
            author: author.into(),
            at: m.at,
            text: crate::questions::display(&m.message),
            files: m
                .message
                .attachments
                .iter()
                .filter_map(|id| project.file(*id).map(|r| r.file.clone()))
                .collect(),
            question: (m.message.is_builder_question() && m.reply.is_none())
                .then_some(m.message.id),
            answered: m.message.is_builder_question() && m.reply.is_some(),
        }),
    };
    if chief_chat {
        for entry in project.chat() {
            match &entry.item {
                ChatItem::Message(id) => {
                    if let Some(m) = project.message(*id) {
                        let who = match m.message.route {
                            Route::BuilderToCeo => "You",
                            Route::CeoToBuilder => "Project lead",
                            _ => "x100",
                        };
                        posts.push(message(m, who));
                    }
                }
                ChatItem::Report { task, report } => {
                    let card = crate::review::card(
                        project,
                        *task,
                        entry.seq,
                        !matches!(report.outcome, x100_core::task::Outcome::Completed),
                    );
                    posts.push(Shown {
                        key: format!("report:{}", entry.seq.0),
                        item: Item::Posted(Posted {
                            author: format!(
                                "Project lead report on {} · {}",
                                project
                                    .task(*task)
                                    .map_or("a task", |t| t.task.title.as_str()),
                                card.words()
                            ),
                            at: entry.at,
                            text: report.summary.clone(),
                            files: vec![],
                            question: None,
                            answered: false,
                        }),
                    });
                }
            }
        }
    }
    posts.extend(
        project
            .messages()
            .filter(|m| matches!(m.message.route, Route::BuilderToAgent{to} if to == agent))
            .map(|m| message(m, "You")),
    );
    if older_unread {
        let floor = items.iter().filter_map(|row| row.item.timestamp()).min();
        posts.retain(|post| post.item.timestamp() >= floor);
    }
    posts.sort_by_key(|row| row.item.timestamp());
    let mut entries = items.drain(..).peekable();
    let mut merged = Vec::new();
    for post in posts {
        // What the builder said comes before what it set off at the same instant; what the chief
        // said comes after the turn that said it.
        let builder = matches!(&post.item, Item::Posted(p) if p.author == "You");
        while entries.peek().is_some_and(|row| {
            let (at, posted) = (row.item.timestamp(), post.item.timestamp());
            if builder { at < posted } else { at <= posted }
        }) {
            merged.push(entries.next().unwrap());
        }
        merged.push(post);
    }
    merged.extend(entries);
    merged
}

/// Reads a historical run in bounded requests, keeping tool calls and their results together
/// when they land on opposite sides of a page boundary.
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
                thread: thread.clone(),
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
    let mut title = match project.driver(info.key.driver).map(|d| &d.driver.why) {
        Some(StartReason::Wake) => "Woken by its inbox".into(),
        Some(StartReason::Handoff(_)) => "Driver handoff".into(),
        Some(StartReason::Resumed { .. }) => "Session resumed".into(),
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
    rows.extend(items(view).into_iter().map(|mut row| {
        row.key = format!("{}:{}", info.key, row.key);
        row
    }));
    rows
}

/// The thread's blocks as what is shown, in order. Calls with nothing between them fold into one
/// [`Work`]. A call that started a subagent is not a call row: its subagent is the card, and
/// where none was captured the call is a [`Item::Delegated`] row, so the result is not lost.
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
            Block::Tool(t) => match out.last_mut() {
                Some(Shown {
                    item: Item::Work(w),
                    ..
                }) => w.tools.push(t.clone()),
                _ => out.push(Shown {
                    key: format!("work:{}", t.call),
                    item: Item::Work(Work {
                        tools: vec![t.clone()],
                    }),
                }),
            },
            Block::Pack(at, text) => out.push(Shown {
                key: format!("pack:{}", at.at.as_millis()),
                item: Item::Pack(at.at, text.chars().count()),
            }),
            Block::Input(at, text) => out.push(Shown {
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
            Block::Thinking(at, text) => {
                thoughts += 1;
                out.push(Shown {
                    key: format!("thinking:{thoughts}"),
                    item: Item::Thinking {
                        at: at.at,
                        text: text.clone(),
                    },
                });
            }
            Block::Subagent(s) => out.push(Shown {
                key: format!("subagent:{}", s.call),
                item: Item::Subagent(s.clone()),
            }),
            Block::Action(a) if a.brief.text.starts_with("env_http ") => {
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
                out.push(Shown {
                    key: format!("action:{}", a.action),
                    item: Item::Work(Work {
                        tools: vec![Tool {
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
                        }],
                    }),
                });
            }
            Block::Action(a) => out.push(Shown {
                key: format!("action:{}", a.action),
                item: Item::Action(a.clone()),
            }),
            Block::TurnStarted(at) => out.push(separator(at, Separator::TurnStarted, out.len())),
            Block::TurnEnded(at, TurnEnd::Completed)
                if matches!(out.last().map(|row| &row.item),
                    Some(Item::Separator(start, Separator::TurnStarted)) if start.turn == at.turn) =>
            {
                out.pop();
            }
            Block::TurnEnded(at, how) => {
                out.push(separator(at, Separator::TurnEnded(how.clone()), out.len()));
            }
            Block::DriverChanged(at, from) => out.push(separator(
                at,
                Separator::DriverChanged {
                    first: from.is_none(),
                },
                out.len(),
            )),
        }
    }
    out
}

fn separator(at: &Stamp, what: Separator, n: usize) -> Shown {
    Shown {
        key: format!("separator:{n}"),
        item: Item::Separator(at.clone(), what),
    }
}

/// How a subagent stands, for its card's dot and word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubState {
    Working,
    Done,
    Failed,
    /// Its spawner is over and it never ended: all that is known is that it was started.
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

/// How `s` stands, given whether the thread that started it is still going.
pub fn sub_state(s: &Subagent, parent_live: bool) -> SubState {
    match &s.ended {
        Some((_, SubEnd::Completed { .. })) => SubState::Done,
        Some((_, SubEnd::Failed { .. })) => SubState::Failed,
        None if parent_live => SubState::Working,
        None => SubState::Unfinished,
    }
}

/// A subagent card's title: its description, else its kind.
pub fn sub_title(s: &Subagent) -> String {
    s.description
        .as_deref()
        .map(|d| one_line(d, 120))
        .filter(|d| !d.is_empty())
        .or_else(|| s.kind.clone())
        .unwrap_or_else(|| "Subagent".into())
}

/// How long it worked: to its end, or for a running one to `now`.
pub fn sub_elapsed(s: &Subagent, now: Timestamp) -> String {
    let to = s.ended.as_ref().map_or(now, |(at, _)| *at);
    let ms = to.as_millis().saturating_sub(s.at.as_millis());
    words::duration(Duration::from_millis(ms))
}

/// What a partial capture lacks, in words.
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

/// The words for a gate step, as an inline action row says them.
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

/// An action as one line: what it was and how it stands.
pub fn action_line(a: &ActionBlock) -> String {
    let text = one_line(&a.brief.text, 160);
    // A brief that already starts with its kind, such as "merge tsk_1", is not said twice.
    let what = if text.starts_with(a.brief.kind.as_str()) {
        text
    } else {
        format!("{} {text}", a.brief.kind)
    };
    format!("x100 · {what} · {}", step_words(a.standing()))
}

/// Whether a thread is going: its driver is in a turn or between turns.
pub fn live(info: &ThreadInfo) -> bool {
    matches!(info.state, ThreadState::Running | ThreadState::Idle)
}

/// The runs of an agent: its drivers' own threads, those going first (in the order they started)
/// then the earlier ones, the newest first. A subagent's thread is no run.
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
    active.sort_by_key(|t| (t.started, t.key.driver));
    earlier.sort_by_key(|t| std::cmp::Reverse((t.started, t.key.driver)));
    Runs { active, earlier }
}

impl Runs {
    /// The run to show first: the newest going, else the newest there was.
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

/// A run's label in a selector: its task's name (given by the caller) and how it stands.
pub fn run_state(info: &ThreadInfo) -> &'static str {
    match info.state {
        ThreadState::Running => "running",
        ThreadState::Idle => "waiting",
        ThreadState::Ended => "ended",
        ThreadState::Failed => "failed",
        ThreadState::Unknown => "ended",
    }
}

/// Whether a thread is one of the agent's work: a driver that is not work is not shown. A driver the state no
/// longer holds is a historical run and is shown.
pub fn is_work(p: &ProjectState, key: &ThreadKey) -> bool {
    p.driver(key.driver)
        .is_none_or(|d| d.driver.purpose == Purpose::Work)
}

/// A run's number among the agent's work drivers, from 1, in the order they started. A run whose
/// driver the state no longer holds, a historical one, is numbered among `all`, the threads listed.
pub fn number(p: &ProjectState, key: &ThreadKey, all: &[ThreadInfo]) -> usize {
    let held = p
        .agent(key.agent)
        .and_then(|a| {
            a.drivers
                .iter()
                .filter(|d| {
                    p.driver(**d)
                        .is_some_and(|r| r.driver.purpose == Purpose::Work)
                })
                .position(|d| *d == key.driver)
        })
        .map(|i| i + 1);
    held.unwrap_or_else(|| {
        let mut runs: Vec<&ThreadInfo> = all.iter().filter(|t| !t.key.is_child()).collect();
        runs.sort_by_key(|t| (t.started, t.key.driver));
        runs.iter()
            .position(|t| t.key.driver == key.driver)
            .map_or(0, |i| i + 1)
    })
}

/// What a run was for: its task's title, else why its driver started.
pub(crate) fn run_title(p: &ProjectState, info: &ThreadInfo) -> String {
    if let Some(task) = info.task.and_then(|t| p.task(t)) {
        return one_line(&task.task.title, 80);
    }
    match p.driver(info.key.driver).map(|d| &d.driver.why) {
        // A driver started for a task is that task's, even where its turns named none.
        Some(StartReason::NewTask { task }) => p
            .task(*task)
            .map_or_else(|| "A new task".into(), |t| one_line(&t.task.title, 80)),
        Some(StartReason::Wake) => "Woken by its inbox".into(),
        Some(StartReason::Handoff(_)) => "Carrying on the work".into(),
        Some(StartReason::Resumed { .. }) => "Resuming its session".into(),
        None => "An earlier run".into(),
    }
}

/// A thread's header: what it was for, and below it where it ran and on what.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    pub title: String,
    /// "Fernleaf · Local · x100/agt_… · Claude Code · sonnet · medium": the project, the machine
    /// it ran on, the branch of its task, and the harness, model and effort.
    pub meta: String,
}

/// The header of the thread `info`. A subagent's is its description, under its kind.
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
    if let Some(record) = p.driver(info.key.driver) {
        parts.push(words::machine(d, record.driver.machine));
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

/// What the foot of a thread says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Foot {
    /// "Waiting on a subagent", "Working", "Ended"; `None` for a thread with nothing to say.
    pub waiting: Option<String>,
    /// Agents going in this thread and under it, and how many there are altogether: "2/2".
    pub active: usize,
    pub total: usize,
    /// The capture is not whole, and why.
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

/// The header's second line: what the thread ran on, and for which task.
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
    use x100_core::thread::Capture;
    use x100_core::thread::{Row, RowItem};
    use x100_core::time::Timestamp;
    use x100_core::transcript::{Item as Entry, Pos, SubEvent};

    fn view(items: Vec<Entry>) -> View {
        let mut v = View::default();
        for (i, item) in items.into_iter().enumerate() {
            let at = Timestamp::from_millis(1_000 + i as u64);
            v.push(Row {
                at,
                origin: x100_core::thread::Origin::Transcript {
                    pos: Pos(i as u64 + 1),
                },
                after: None,
                turn: Some(1),
                item: RowItem::Entry { item },
            });
        }
        v
    }

    fn call(id: &str, name: &str, input: Value) -> Entry {
        Entry::ToolCall {
            call: id.into(),
            name: name.into(),
            input,
        }
    }

    fn result(id: &str) -> Entry {
        Entry::ToolResult {
            call: id.into(),
            output: "ok".into(),
            is_error: false,
        }
    }

    #[test]
    fn work_between_messages_folds_into_one_summary_row_and_a_message_breaks_it() {
        let v = view(vec![
            Entry::Text {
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
            Entry::Text {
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
                Item::Work(_) => "work",
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, ["message", "work", "message", "work"]);
        let summaries: Vec<String> = shown
            .iter()
            .filter_map(|s| match &s.item {
                Item::Work(w) => Some(w.summary()),
                _ => None,
            })
            .collect();
        // Two edits of one file are one file changed.
        assert_eq!(
            summaries,
            ["Changed 1 file and ran 1 command", "Ran 2 commands"]
        );
        assert!(matches!(&shown[3].item, Item::Work(w) if w.running()));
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
                "mcp__x100__comment",
                serde_json::json!({"to": "tsk_1", "body": "b"})
            )),
            "comment tsk_1"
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
            Entry::Subagent {
                call: "toolu_a".into(),
                event: SubEvent::Started {
                    kind: Some("Explore".into()),
                    description: Some("look".into()),
                    model: None,
                    agent: None,
                },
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

    fn info(driver: u128, state: ThreadState, started: u64) -> ThreadInfo {
        ThreadInfo {
            key: ThreadKey::driver(
                x100_core::id::AgentId::from_u128(1),
                x100_core::id::DriverId::from_u128(driver),
            ),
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
            historical: false,
            terminal: false,
        }
    }

    #[test]
    fn a_run_whose_driver_the_state_no_longer_holds_is_numbered_among_the_runs_listed() {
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
        let number = |driver: u128| {
            let key = ThreadKey::driver(f.research, x100_core::id::DriverId::from_u128(driver));
            super::number(&p, &key, &all)
        };
        // Not the 0 that said nothing of which it was: the order they started.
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
        let ids = |v: &[ThreadInfo]| v.iter().map(|t| t.key.driver).collect::<Vec<_>>();
        assert_eq!(
            ids(&runs.active),
            [
                x100_core::id::DriverId::from_u128(3),
                x100_core::id::DriverId::from_u128(2)
            ]
        );
        assert_eq!(
            ids(&runs.earlier),
            [
                x100_core::id::DriverId::from_u128(4),
                x100_core::id::DriverId::from_u128(1)
            ]
        );
        assert_eq!(
            runs.current().map(|t| t.key.driver),
            Some(x100_core::id::DriverId::from_u128(2))
        );
        // With none going, the newest there was.
        let none = super::runs(&[
            info(1, ThreadState::Ended, 10),
            info(4, ThreadState::Failed, 40),
        ]);
        assert_eq!(
            none.current().map(|t| t.key.driver),
            Some(x100_core::id::DriverId::from_u128(4))
        );
    }

    #[test]
    fn the_foot_says_what_a_live_thread_waits_on_and_counts_the_agents_in_it() {
        let v = view(vec![
            Entry::Subagent {
                call: "a".into(),
                event: SubEvent::Started {
                    kind: None,
                    description: Some("one".into()),
                    model: None,
                    agent: None,
                },
            },
            Entry::Subagent {
                call: "b".into(),
                event: SubEvent::Started {
                    kind: None,
                    description: Some("two".into()),
                    model: None,
                    agent: None,
                },
            },
            Entry::Subagent {
                call: "b".into(),
                event: SubEvent::Ended {
                    how: SubEnd::Completed { summary: None },
                },
            },
        ]);
        let live = foot(&info(1, ThreadState::Running, 0), &v);
        assert_eq!(live.waiting.as_deref(), Some("Waiting on a subagent"));
        assert_eq!(live.count(), "2/3");
        // The run is over and a subagent never ended: it is unfinished, not working, and the
        // foot does not say the thread waits on it.
        let over = foot(&info(1, ThreadState::Ended, 0), &v);
        assert_eq!(over.waiting.as_deref(), Some("Ended"));
        assert_eq!(over.count(), "0/3");
        let sub = v.subagent_of("a").unwrap();
        assert_eq!(sub_state(sub, true), SubState::Working);
        assert_eq!(sub_state(sub, false), SubState::Unfinished);
    }
}

#[cfg(test)]
mod empty_turn_tests {
    use super::*;

    #[test]
    fn empty_completed_turns_disappear_but_failures_stay_visible() {
        let stamp = Stamp {
            at: Timestamp::from_millis(1),
            turn: Some(1),
        };
        let view = View {
            blocks: vec![
                Block::TurnStarted(stamp.clone()),
                Block::TurnEnded(stamp.clone(), TurnEnd::Completed),
                Block::TurnStarted(stamp.clone()),
                Block::TurnEnded(stamp, TurnEnd::Interrupted),
            ],
        };
        let shown = items(&view);
        assert_eq!(shown.len(), 2);
        assert!(matches!(
            shown[1].item,
            Item::Separator(_, Separator::TurnEnded(TurnEnd::Interrupted))
        ));
    }
}

#[cfg(test)]
mod post_order_tests {
    use super::*;

    /// The builder's first message in the Fernleaf fixture, its chief and when it was sent.
    fn first_message() -> (ProjectState, x100_core::id::AgentId, Timestamp, String) {
        let project = ProjectState::fold(&x100_core::testing::fernleaf().log).unwrap();
        let ceo = project.project().unwrap().ceo;
        let (at, text) = project
            .messages()
            .find(|m| m.message.route == x100_core::message::Route::BuilderToCeo)
            .map(|m| (m.at, crate::questions::display(&m.message)))
            .expect("the builder wrote to the project lead");
        (project, ceo, at, format!("You: {text}"))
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
                Item::Posted(post) => format!("{}: {}", post.author, post.text),
                Item::Message { text, .. } => text.clone(),
                _ => String::new(),
            })
            .collect()
    }

    #[test]
    fn what_the_builder_said_is_before_what_it_set_off_in_the_same_millisecond() {
        let (project, ceo, at, you) = first_message();
        let rows = with_posts(vec![said(at, "the turn it set off")], &project, ceo, true);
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
        let (project, ceo, at, you) = first_message();
        let later = Timestamp::from_millis(at.as_millis() + 1_000);
        let rows = vec![said(later, "a later run")];
        let held = with_posts_from(rows.clone(), &project, ceo, true, true);
        assert!(!order(&held).contains(&you), "{:?}", order(&held));
        let all = with_posts_from(rows, &project, ceo, true, false);
        assert!(order(&all).contains(&you));
    }
}
