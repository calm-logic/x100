//! Threads: what one driver saw and did, in the order it happened, with what x100 did about it.
//!
//! **Decided by the owner, 2026-12-03:** "rather than showing TUI for agents and subagents, use
//! 'threads' similar to how they work in T3 code (all context is in the thread similar to how it
//! is inside of Claude code, subagents are linked off from the thread alongside tool calls,
//! thoughts, actions)".
//!
//! A thread is selected by [`ThreadKey`]: an agent's driver, which is the execution until runs
//! exist, and for a subagent the tool call that spawned it. It is read from two logs that have no
//! shared order: the agent's transcript, whose positions count per agent, and the project's log,
//! whose sequence numbers count per project and which holds what the gate did about the driver's
//! actions. One [`Cursor`] holds a place in each, so a page boundary can fall between two
//! project events, and reading to the end and then following lose nothing and repeat nothing.
//!
//! The rows of a page are the two sources merged, taking the earlier head of the two each time, so
//! each source keeps its own order whatever its clocks said. An entry stored with the log event it
//! came after (`Entry::after`) goes after that event and before the next, which is what happened
//! first, whatever the clock says: a follower that hears an event and then an entry, and a reader
//! that reads both later, agree. An entry stored before that was kept is placed by its time, the
//! transcript before the log where the milliseconds are equal.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::action::{ActionEvent, Request, Risk};
use crate::event::Seq;
use crate::id::{ActionId, AgentId, DriverId, HarnessId, TaskId};
use crate::time::Timestamp;
use crate::transcript::{
    Entry, Item, Partial, Pos, SubEnd, SubEvent, TurnEnd, UNATTRIBUTED_PREFIX,
};

/// Which thread: a driver of an agent, or one subagent of it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ThreadKey {
    pub agent: AgentId,
    pub driver: DriverId,
    /// The spawning tool call's id; `None` for the driver's own thread. `agent:<id>` for a
    /// subagent no call could be joined to.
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

    /// The driver's own thread, whichever thread this is.
    pub fn parent(&self) -> Self {
        Self {
            call: None,
            ..self.clone()
        }
    }

    /// Whether this is a subagent's thread.
    pub fn is_child(&self) -> bool {
        self.call.is_some()
    }

    /// Whether this subagent could not be joined to the call that spawned it.
    pub fn is_unattributed(&self) -> bool {
        self.call
            .as_deref()
            .is_some_and(|c| c.starts_with(UNATTRIBUTED_PREFIX))
    }
}

/// `agt_…/drv_…` or, for a subagent, `agt_…/drv_…/<call>`. The call is the rest of the text, so
/// a provider's id with a slash in it still reads back.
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

/// A place in a thread: the last position read in each of its two sources. `None` is the start.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Cursor {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript: Option<Pos>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub events: Option<Seq>,
}

/// Where a row came from, which is also its number in its source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "snake_case")]
pub enum Origin {
    Transcript { pos: Pos },
    Event { seq: Seq },
}

impl Origin {
    fn rank(self) -> u8 {
        match self {
            Origin::Transcript { .. } => 0,
            Origin::Event { .. } => 1,
        }
    }

    fn number(self) -> u64 {
        match self {
            Origin::Transcript { pos } => pos.0,
            Origin::Event { seq } => seq.0,
        }
    }
}

/// One row of a thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    pub at: Timestamp,
    pub origin: Origin,
    /// For a transcript row, the last event of the project's log when it was stored, if kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Seq>,
    /// The turn of the driver it belongs to, where known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<u32>,
    pub item: RowItem,
}

impl Row {
    /// Whether this transcript row comes before the project's event row `event`.
    fn before(&self, event: &Row) -> bool {
        match (self.origin, self.after, event.origin) {
            // Stored after event `k`, so before the events that come after `k`.
            (Origin::Transcript { .. }, Some(k), Origin::Event { seq }) => k < seq,
            _ => {
                (self.at, self.origin.rank(), self.origin.number())
                    <= (event.at, event.origin.rank(), event.origin.number())
            }
        }
    }

    pub fn of_entry(pos: Pos, entry: &Entry) -> Row {
        Row {
            at: entry.at,
            origin: Origin::Transcript { pos },
            after: entry.after,
            turn: entry.turn,
            item: RowItem::Entry {
                item: entry.item.clone(),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RowItem {
    /// Something the driver's transcript holds.
    Entry { item: Item },
    /// A step of what the gate did about one of the driver's actions.
    Action(ActionRow),
}

/// One step of one action, as the project's log recorded it. Steps of one action share its id,
/// so a reader folds them into one row, from proposal to disposition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionRow {
    pub action: ActionId,
    pub brief: ActionBrief,
    pub step: Step,
}

/// What an action asked for, in words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionBrief {
    /// `tool`, `command`, `egress` or `merge`.
    pub kind: String,
    /// The tool's name, the command, the request out or the task merged.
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

/// The rows after a cursor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slice {
    pub rows: Vec<Row>,
    /// Where to read from next.
    pub cursor: Cursor,
    /// Whether the thread held more than this page when it was read. `false` means the reader is
    /// caught up, and follows from `cursor`.
    pub more: bool,
}

/// Merges what each source holds after the cursor into one page of at most `limit` rows, advancing
/// the cursor over exactly the rows taken. Each input is in its source's own order.
///
/// `more` is true when either source holds rows beyond the page, or filled its own page and may
/// hold more than it was asked for.
pub fn merge(
    from: Cursor,
    transcript: Vec<(Pos, Entry)>,
    actions: Vec<(Seq, Timestamp, ActionRow)>,
    limit: usize,
) -> Slice {
    let (read_t, read_a) = (transcript.len(), actions.len());
    let mut t = transcript.into_iter().peekable();
    let mut a = actions.into_iter().peekable();
    let mut cursor = from;
    let mut rows = Vec::new();
    while rows.len() < limit {
        let next_t = t.peek().map(|(pos, e)| Row::of_entry(*pos, e));
        let next_a = a.peek().map(|(seq, at, row)| Row {
            at: *at,
            origin: Origin::Event { seq: *seq },
            after: None,
            turn: None,
            item: RowItem::Action(row.clone()),
        });
        let take_transcript = match (&next_t, &next_a) {
            (None, None) => break,
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (Some(x), Some(y)) => x.before(y),
        };
        if take_transcript {
            let row = next_t.expect("a transcript head");
            cursor.transcript = Some(Pos(row.origin.number()));
            t.next();
            rows.push(row);
        } else {
            let row = next_a.expect("an action head");
            cursor.events = Some(Seq(row.origin.number()));
            a.next();
            rows.push(row);
        }
    }
    let more = t.peek().is_some() || a.peek().is_some() || read_t >= limit || read_a >= limit;
    Slice { rows, cursor, more }
}

/// How a thread's capture stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Capture {
    Whole,
    /// The harness gives only a summary, a gap or an unattributed child, as `why` says.
    Partial {
        why: Vec<Partial>,
    },
}

impl Capture {
    pub fn is_partial(&self) -> bool {
        matches!(self, Capture::Partial { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadState {
    /// Its driver is in a turn, starting or compacting, or its subagent has not ended.
    Running,
    /// Its driver is between turns.
    Idle,
    Ended,
    Failed,
    /// Entries only: the driver's record is gone or the subagent's end was never seen.
    Unknown,
}

/// A thread's header: what the list shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadInfo {
    pub key: ThreadKey,
    /// The task its driver acted for, where the entries or the driver's record say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<HarnessId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<crate::effort::Effort>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<Timestamp>,
    pub state: ThreadState,
    /// How it ended, in words, once it has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub how: Option<String>,
    /// Entries in its transcript.
    pub entries: u64,
    pub capture: Capture,
    /// A subagent's kind and the description its spawner gave it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Written before threads were kept: the whole of a driver's entries as one historical
    /// transcript, with no task, turns or subagents.
    #[serde(default)]
    pub historical: bool,
    /// The driver's own program runs in a terminal that is recorded, which `terminal.read` reads.
    /// What the program drew and asked there, such as a dialog it shows only on its screen, is not
    /// in the thread: the raw terminal is where to look for it.
    #[serde(default)]
    pub terminal: bool,
}

/// A thread as it reads, built a row at a time from [`Row`]s so a page, a whole thread and a
/// followed one assemble the same way. Calls, their output and their results, a subagent's start
/// and end, and an action's steps each fold into one block.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct View {
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stamp {
    pub at: Timestamp,
    pub turn: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Pack(Stamp, String),
    Input(Stamp, String),
    Text(Stamp, String),
    Thinking(Stamp, String),
    Tool(Tool),
    Subagent(Subagent),
    Action(ActionBlock),
    TurnStarted(Stamp),
    TurnEnded(Stamp, TurnEnd),
    DriverChanged(Stamp, Option<DriverId>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tool {
    pub at: Timestamp,
    pub turn: Option<u32>,
    pub call: String,
    pub name: String,
    pub input: serde_json::Value,
    /// Output that came while it ran.
    pub live: String,
    /// `None` while it runs.
    pub result: Option<(String, bool)>,
}

impl Tool {
    /// Whether the harness may have started a subagent with this call.
    pub fn spawns(&self) -> bool {
        spawns_subagent(&self.name)
    }
}

/// The names the harnesses give the tool that starts a subagent: Claude Code's `Agent` (`Task`
/// before 2.1.3xx), Antigravity's `invoke_subagent`, Codex's `spawn_agent`.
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
    /// The key of its thread, under its spawner's.
    pub fn key(&self, parent: &ThreadKey) -> ThreadKey {
        parent.child(self.call.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionBlock {
    pub at: Timestamp,
    pub action: ActionId,
    pub brief: ActionBrief,
    /// Each step with its time, in order.
    pub steps: Vec<(Timestamp, Step)>,
}

impl ActionBlock {
    /// How the action stands: its latest ruling or outcome.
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
    pub fn push(&mut self, row: Row) {
        let stamp = Stamp {
            at: row.at,
            turn: row.turn,
        };
        match row.item {
            RowItem::Action(a) => self.action(row.at, a),
            RowItem::Entry { item } => self.item(stamp, item),
        }
    }

    pub fn extend(&mut self, rows: impl IntoIterator<Item = Row>) {
        for row in rows {
            self.push(row);
        }
    }

    fn item(&mut self, at: Stamp, item: Item) {
        match item {
            Item::StartPack { text } => self.blocks.push(Block::Pack(at, text)),
            Item::TurnStarted => self.blocks.push(Block::TurnStarted(at)),
            Item::Input { text, .. } => self.blocks.push(Block::Input(at, text)),
            Item::Text { text } => self.blocks.push(Block::Text(at, text)),
            Item::Thinking { text } => self.blocks.push(Block::Thinking(at, text)),
            Item::ToolCall { call, name, input } => self.blocks.push(Block::Tool(Tool {
                at: at.at,
                turn: at.turn,
                call,
                name,
                input,
                live: String::new(),
                result: None,
            })),
            Item::ToolOutput { call, chunk } => {
                if let Some(t) = self.tool(&call) {
                    t.live.push_str(&chunk);
                }
            }
            Item::ToolResult {
                call,
                output,
                is_error,
            } => {
                if let Some(t) = self.tool(&call) {
                    t.result = Some((output, is_error));
                }
            }
            // What a turn used is in the ledger; a thread is what was said and done.
            Item::Usage { .. } => {}
            Item::TurnEnded { how } => self.blocks.push(Block::TurnEnded(at, how)),
            Item::DriverChanged { from } => self.blocks.push(Block::DriverChanged(at, from)),
            Item::Subagent { call, event } => self.subagent(at, call, event),
        }
    }

    fn tool(&mut self, call: &str) -> Option<&mut Tool> {
        self.blocks.iter_mut().rev().find_map(|b| match b {
            Block::Tool(t) if t.call == call => Some(t),
            _ => None,
        })
    }

    fn subagent(&mut self, at: Stamp, call: String, event: SubEvent) {
        let found = self
            .blocks
            .iter()
            .position(|b| matches!(b, Block::Subagent(s) if s.call == call));
        let index = found.unwrap_or_else(|| {
            self.blocks.push(Block::Subagent(Subagent {
                at: at.at,
                turn: at.turn,
                call: call.clone(),
                kind: None,
                description: None,
                model: None,
                agent: None,
                ended: None,
                partial: Vec::new(),
            }));
            self.blocks.len() - 1
        });
        let Block::Subagent(s) = &mut self.blocks[index] else {
            return;
        };
        match event {
            SubEvent::Started {
                kind,
                description,
                model,
                agent,
            } => {
                s.kind = kind.or(s.kind.take());
                s.description = description.or(s.description.take());
                s.model = model.or(s.model.take());
                s.agent = agent.or(s.agent.take());
            }
            SubEvent::Ended { how } => s.ended = Some((at.at, how)),
            SubEvent::Partial { why } => {
                if !s.partial.contains(&why) {
                    s.partial.push(why);
                }
            }
        }
    }

    fn action(&mut self, at: Timestamp, row: ActionRow) {
        let found = self.blocks.iter_mut().rev().find_map(|b| match b {
            Block::Action(a) if a.action == row.action => Some(a),
            _ => None,
        });
        match found {
            Some(a) => a.steps.push((at, row.step)),
            None => self.blocks.push(Block::Action(ActionBlock {
                at,
                action: row.action,
                brief: row.brief,
                steps: vec![(at, row.step)],
            })),
        }
    }

    /// The subagent block of a call, if one has been seen.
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

    fn entry(at: u64, item: Item) -> Entry {
        Entry::new(Timestamp::from_millis(at), DriverId::from_u128(1), item)
    }

    fn text(at: u64, t: &str) -> Entry {
        entry(at, Item::Text { text: t.into() })
    }

    fn action(at: u64, seq: u64, step: Step) -> (Seq, Timestamp, ActionRow) {
        (
            Seq(seq),
            Timestamp::from_millis(at),
            ActionRow {
                action: ActionId::from_u128(9),
                brief: ActionBrief {
                    kind: "command".into(),
                    text: "ls".into(),
                },
                step,
            },
        )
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
    fn rows_of_equal_time_put_the_transcript_before_the_log_and_each_in_its_own_order() {
        let page = merge(
            Cursor::default(),
            vec![
                (Pos(1), text(5, "a")),
                (Pos(2), text(5, "b")),
                (Pos(3), text(9, "c")),
            ],
            vec![
                action(5, 40, Step::Proposed),
                action(5, 41, Step::Held),
                action(7, 50, Step::Denied),
            ],
            10,
        );
        let order: Vec<_> = page.rows.iter().map(|r| r.origin).collect();
        assert_eq!(
            order,
            vec![
                Origin::Transcript { pos: Pos(1) },
                Origin::Transcript { pos: Pos(2) },
                Origin::Event { seq: Seq(40) },
                Origin::Event { seq: Seq(41) },
                Origin::Event { seq: Seq(50) },
                Origin::Transcript { pos: Pos(3) },
            ]
        );
        assert_eq!(
            page.cursor,
            Cursor {
                transcript: Some(Pos(3)),
                events: Some(Seq(50))
            }
        );
    }

    #[test]
    fn a_page_that_ends_between_two_project_events_resumes_from_the_cursor_with_nothing_lost() {
        let all = |from: Cursor, limit: usize| {
            let t: Vec<_> = (1..=2u64).map(|i| (Pos(i), text(5, "t"))).collect();
            let a: Vec<_> = (1..=3u64).map(|i| action(5, 100 + i, Step::Held)).collect();
            let t = t
                .into_iter()
                .filter(|(p, _)| Some(*p) > from.transcript)
                .collect();
            let a = a
                .into_iter()
                .filter(|(s, _, _)| Some(*s) > from.events)
                .collect();
            merge(from, t, a, limit)
        };
        let mut cursor = Cursor::default();
        let mut seen = Vec::new();
        loop {
            let page = all(cursor, 2);
            seen.extend(page.rows.iter().map(|r| r.origin));
            cursor = page.cursor;
            if !page.more {
                break;
            }
        }
        let whole = all(Cursor::default(), 100)
            .rows
            .iter()
            .map(|r| r.origin)
            .collect::<Vec<_>>();
        assert_eq!(seen, whole, "paged and whole reads agree");
        assert_eq!(seen.len(), 5);
    }

    #[test]
    fn a_view_folds_a_call_its_output_and_result_and_an_actions_steps() {
        let mut view = View::default();
        let at = Timestamp::from_millis(1);
        let rows = [
            Item::ToolCall {
                call: "c1".into(),
                name: "Bash".into(),
                input: serde_json::json!({"command": "ls"}),
            },
            Item::ToolOutput {
                call: "c1".into(),
                chunk: "a\n".into(),
            },
            Item::ToolResult {
                call: "c1".into(),
                output: "a\nb\n".into(),
                is_error: false,
            },
            Item::Subagent {
                call: "c2".into(),
                event: SubEvent::Started {
                    kind: Some("Explore".into()),
                    description: Some("look".into()),
                    model: None,
                    agent: None,
                },
            },
            Item::Subagent {
                call: "c2".into(),
                event: SubEvent::Ended {
                    how: SubEnd::Completed { summary: None },
                },
            },
        ];
        for (i, item) in rows.into_iter().enumerate() {
            view.push(Row::of_entry(
                Pos(i as u64 + 1),
                &Entry::new(at, DriverId::from_u128(1), item),
            ));
        }
        for (i, step) in [Step::Proposed, Step::Held, Step::Approved]
            .into_iter()
            .enumerate()
        {
            let (seq, at, row) = action(2, 10 + i as u64, step);
            view.push(Row {
                after: None,
                at,
                origin: Origin::Event { seq },
                turn: None,
                item: RowItem::Action(row),
            });
        }
        assert_eq!(view.blocks.len(), 3, "{:#?}", view.blocks);
        let Block::Tool(t) = &view.blocks[0] else {
            panic!()
        };
        assert_eq!(t.live, "a\n");
        assert_eq!(t.result, Some(("a\nb\n".into(), false)));
        assert!(view.subagent_of("c2").unwrap().ended.is_some());
        let Block::Action(a) = &view.blocks[2] else {
            panic!()
        };
        assert_eq!(a.steps.len(), 3);
        assert_eq!(a.standing(), &Step::Approved);
    }
}
