use std::fmt::Write as _;

use x100_core::id::AgentId;
use x100_core::thread::{
    ActionBlock, Block, InputKind, Partial, Pos, ReadState, Step, SubEnd, Subagent, ThreadInfo,
    ThreadItem, ThreadKey, ThreadState, Tool, TurnEnd, View,
};

use crate::words;

#[derive(Debug, Clone, Copy)]
pub struct Show {
    pub call: usize,
    pub result: usize,
    pub words: usize,
}

impl Show {
    pub const FULL: Show = Show {
        call: 4_000,
        result: 6_000,
        words: 20_000,
    };
}

pub fn cursor_text(c: Option<Pos>) -> String {
    c.map_or(String::new(), |p| p.0.to_string())
}

fn clip(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((i, _)) => format!("{}… [{} characters]", &text[..i], text.chars().count()),
        None => text.to_owned(),
    }
}

fn indented(text: &str) -> String {
    text.trim_end().replace('\n', "\n    ")
}

fn state_word(s: ThreadState) -> &'static str {
    match s {
        ThreadState::Running => "running",
        ThreadState::Idle => "between turns",
        ThreadState::Ended => "ended",
        ThreadState::Failed => "failed",
        ThreadState::Unknown => "state unknown",
    }
}

fn partial_words(why: &[Partial]) -> String {
    why.iter()
        .map(|p| match p {
            Partial::SummaryOnly => "the summary only".to_owned(),
            Partial::Unattributed => "its call could not be told".to_owned(),
            Partial::Gap { detail } => format!("a gap: {detail}"),
        })
        .collect::<Vec<_>>()
        .join("; ")
}

pub(crate) fn info_line(t: &ThreadInfo, name_of: &dyn Fn(AgentId) -> String) -> String {
    let mut out = format!("{}", t.key);
    if t.key.is_child() {
        let what = t.kind.as_deref().unwrap_or("subagent");
        let _ = write!(out, " · {what}");
        if let Some(d) = &t.description {
            let _ = write!(out, " \"{}\"", clip(d, 80));
        }
        let _ = write!(out, " of {}", t.key.parent());
    } else {
        let _ = write!(out, " · {}", name_of(t.key.agent));
    }
    if let Some(task) = t.task {
        let _ = write!(out, " · {task}");
    }
    if let Some(model) = &t.model {
        let _ = write!(out, " · {model}");
        if let Some(effort) = t.effort {
            let _ = write!(out, " at {effort:?}");
        }
    }
    let _ = write!(out, " · {}", state_word(t.state));
    if let Some(how) = &t.how {
        let _ = write!(out, " ({how})");
    }
    if let Some(at) = t.started {
        let _ = write!(out, " · from {}", words::moment(at));
    }
    if let Some(at) = t.ended {
        let _ = write!(out, " to {}", words::moment(at));
    }
    let _ = write!(out, " · {} entries", t.entries);
    if let x100_core::thread::Capture::Partial { why } = &t.capture {
        let _ = write!(out, " · PARTIAL: {}", partial_words(why));
    }
    out
}

pub fn list(threads: &[ThreadInfo], name_of: &dyn Fn(AgentId) -> String) -> String {
    if threads.is_empty() {
        return "No threads.\n".into();
    }
    let mut out = String::new();
    for t in threads {
        let _ = writeln!(out, "- {}", info_line(t, name_of));
    }
    out
}

pub fn page(
    info: &ThreadInfo,
    rows: Vec<ThreadItem>,
    next: Option<Pos>,
    more: bool,
    show: Show,
    name_of: &dyn Fn(AgentId) -> String,
) -> String {
    let mut out = format!("Thread {}\n", info_line(info, name_of));
    let mut view = View::default();
    view.extend(rows);
    if view.blocks.is_empty() {
        out.push_str("No rows after this cursor.\n");
    }
    for block in &view.blocks {
        match block {
            Block::Pack(at, text) => {
                let _ = writeln!(
                    out,
                    "{} system prompt ({} characters)",
                    words::moment(at.at),
                    text.chars().count()
                );
            }
            Block::Input(at, kind, text, read_state) => {
                let tag = match (kind, read_state) {
                    (InputKind::Steer, Some(ReadState::Unread)) => " steer [unread]",
                    (InputKind::Steer, Some(ReadState::Read)) => " steer [read]",
                    (InputKind::Steer, None) => " steer",
                    (InputKind::InitialContext, _) => " initial context",
                    (InputKind::WaitResult, _) => " wait result",
                    _ => " input",
                };
                let _ = writeln!(
                    out,
                    "{}{}{tag}:\n    {}",
                    words::moment(at.at),
                    turn(at.turn),
                    indented(&clip(text, show.words))
                );
            }
            Block::Text { at, text, .. } => {
                let _ = writeln!(
                    out,
                    "{} says:\n    {}",
                    words::moment(at.at),
                    indented(&clip(text, show.words))
                );
            }
            Block::Thinking(at, text) => {
                let _ = writeln!(
                    out,
                    "{} thinks:\n    {}",
                    words::moment(at.at),
                    indented(&clip(text, show.words))
                );
            }
            Block::Tool(t) => tool(&mut out, t, &view, &info.key, show),
            Block::Subagent(s) => subagent(&mut out, s, &info.key),
            Block::Action(a) => action(&mut out, a),
            Block::Compaction(at, detail) => {
                let what = detail.as_deref().unwrap_or("context compacted");
                let _ = writeln!(
                    out,
                    "{} compaction: {}",
                    words::moment(at.at),
                    clip(what, 300)
                );
            }
            Block::Warning(at, text) => {
                let _ = writeln!(out, "{} warning: {}", words::moment(at.at), clip(text, 300));
            }
            Block::Error(at, text) => {
                let _ = writeln!(out, "{} error: {}", words::moment(at.at), clip(text, 300));
            }
            Block::CaptureGap(at, why) => {
                let _ = writeln!(
                    out,
                    "{} capture gap: {}",
                    words::moment(at.at),
                    partial_words(std::slice::from_ref(why))
                );
            }
            Block::TurnStarted(at) => {
                let _ = writeln!(
                    out,
                    "{} turn{} started",
                    words::moment(at.at),
                    turn(at.turn)
                );
            }
            Block::TurnEnded(at, how) => {
                let how = match how {
                    TurnEnd::Completed => "ended".to_owned(),
                    TurnEnd::Failed { detail } => format!("failed: {}", clip(detail, 300)),
                    TurnEnd::Interrupted => "interrupted".to_owned(),
                };
                let _ = writeln!(out, "{} turn{} {how}", words::moment(at.at), turn(at.turn));
            }
            Block::ConnectionStarted(at, from, model) => {
                let _ = match from {
                    Some(d) => writeln!(
                        out,
                        "{} connection changed from {d}, now on {model}",
                        words::moment(at.at)
                    ),
                    None => writeln!(
                        out,
                        "{} the agent's first connection, on {model}",
                        words::moment(at.at)
                    ),
                };
            }
            Block::ModelChanged(at, model, effort) => {
                let effort = effort.map_or(String::new(), |e| {
                    format!(" at {} effort", words::effort(e))
                });
                let _ = writeln!(
                    out,
                    "{} the model changed to {model}{effort}",
                    words::moment(at.at)
                );
            }
            Block::LeadMessage { at, text, .. } => {
                let _ = writeln!(out, "{} message: {}", words::moment(*at), clip(text, 800));
            }
            Block::LeadReport {
                at, task, summary, ..
            } => {
                let _ = writeln!(
                    out,
                    "{} report {task}: {}",
                    words::moment(*at),
                    clip(summary, 800)
                );
            }
            Block::CannotSee { at, task, what, .. } => {
                let _ = writeln!(
                    out,
                    "{} cannot see the work on {task}: {}",
                    words::moment(*at),
                    clip(what, 800)
                );
            }
            Block::Need { need, .. } => {
                let state = if need.is_open() { "open" } else { "settled" };
                let _ = writeln!(
                    out,
                    "{} needs the builder ({state}): {}",
                    words::moment(need.waiting.since),
                    crate::waiting::label(&need.waiting)
                );
            }
            Block::Post {
                at, author, text, ..
            } => {
                let _ = writeln!(out, "{} {author}: {}", words::moment(*at), clip(text, 800));
            }
        }
    }
    let key = info.key.to_string();
    let cursor = cursor_text(next);
    if more {
        let _ = writeln!(out, "More: `thread` thread={key} after={cursor}");
    } else {
        let _ = writeln!(
            out,
            "Caught up. Read on later with `thread` thread={key} after={cursor}"
        );
    }
    out
}

fn turn(n: Option<u32>) -> String {
    n.map_or(String::new(), |n| format!(" [turn {n}]"))
}

fn tool(out: &mut String, t: &Tool, view: &View, parent: &ThreadKey, show: Show) {
    let mut line = format!(
        "{} calls {} {}",
        words::moment(t.at),
        t.name,
        clip(&t.input.to_string(), show.call)
    );
    match &t.result {
        Some((text, true)) => {
            let _ = write!(line, "\n    error: {}", indented(&clip(text, show.result)));
        }
        Some((text, false)) => {
            let _ = write!(line, "\n    result: {}", indented(&clip(text, show.result)));
        }
        None if !t.live.is_empty() => {
            let _ = write!(
                line,
                "\n    running, output so far: {}",
                indented(&clip(&t.live, show.result))
            );
        }
        None => line.push_str("\n    no result yet"),
    }
    let _ = writeln!(out, "{line}");
    if t.spawns() && view.subagent_of(&t.call).is_none() {
        let _ = writeln!(
            out,
            "    subagent: its own thread is not in these rows. If it was captured it is `thread` \
             thread={}; where the harness gives only the summary, the result above is all there is \
             (summary only).",
            parent.child(t.call.clone())
        );
    }
}

fn subagent(out: &mut String, s: &Subagent, parent: &ThreadKey) {
    let _ = write!(
        out,
        "{} subagent {}",
        words::moment(s.at),
        s.kind.as_deref().unwrap_or("")
    );
    if let Some(d) = &s.description {
        let _ = write!(out, " \"{}\"", clip(d, 120));
    }
    if let Some(m) = &s.model {
        let _ = write!(out, " on {m}");
    }
    match &s.ended {
        Some((at, SubEnd::Completed { summary })) => {
            let _ = write!(out, ", ended {}", words::moment(*at));
            if let Some(summary) = summary {
                let _ = write!(out, ": {}", clip(summary, 300));
            }
        }
        Some((at, SubEnd::Failed { detail })) => {
            let _ = write!(
                out,
                ", failed {}: {}",
                words::moment(*at),
                clip(detail, 300)
            );
        }
        None => out.push_str(", still running"),
    }
    let _ = write!(out, "\n    its thread: {}", s.key(parent));
    if !s.partial.is_empty() {
        let _ = write!(out, "\n    PARTIAL: {}", partial_words(&s.partial));
    }
    out.push('\n');
}

fn action(out: &mut String, a: &ActionBlock) {
    let steps = a
        .steps
        .iter()
        .map(|(at, s)| format!("{} {}", words::moment(*at), step(s)))
        .collect::<Vec<_>>()
        .join(", ");
    let _ = writeln!(
        out,
        "{} gate: {} {} ({}) → {steps}",
        words::moment(a.at),
        a.brief.kind,
        clip(&a.brief.text, 200),
        a.action
    );
}

fn step(s: &Step) -> String {
    match s {
        Step::Proposed => "proposed".into(),
        Step::Classified { risk, why } => format!("rated {risk:?} ({})", clip(why, 160)),
        Step::Allowed => "allowed".into(),
        Step::Held => "held for the builder".into(),
        Step::Approved => "approved".into(),
        Step::Denied => "denied".into(),
        Step::CarriedOut => "carried out".into(),
        Step::EnvironmentHttp(e) => format!(
            "environment HTTP {:?}: {}",
            e.status,
            serde_json::to_string(e).expect("HTTP evidence serializes")
        ),
        Step::Failed { error } => format!("failed: {}", clip(error, 200)),
    }
}
