use std::collections::HashMap;

use super::*;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct View {
    pub blocks: Vec<Block>,
    pub after: Vec<Seq>,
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
    Text {
        at: Stamp,
        item: String,
        text: String,
    },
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
    ConnectionStarted(Stamp, Option<Lease>, String),
    ModelChanged(Stamp, String, Option<Effort>),
    LeadMessage {
        at: Timestamp,
        message: MessageId,
        route: Route,
        text: String,
        attachments: Vec<FileId>,
        question: Option<Question>,
        written: Option<Written>,
    },
    LeadReport {
        at: Timestamp,
        task: TaskId,
        seq: Seq,
        outcome: Outcome,
        summary: String,
    },
    CannotSee {
        at: Timestamp,
        task: TaskId,
        run: RunId,
        what: String,
    },
    Need {
        item: String,
        need: crate::need::Need,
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
        let after = row.after;
        match row.body {
            ItemBody::Input {
                kind: InputKind::StartPack,
                text,
                ..
            } => self.upsert_block(key, Block::Pack(stamp, text)),
            ItemBody::Input { kind, text, .. } => {
                self.upsert_block(key, Block::Input(stamp, kind, text, row.read_state))
            }
            ItemBody::Text { text } => self.upsert_text(key, stamp, text),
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
            ItemBody::ConnectionStarted { from, model, .. } => {
                self.upsert_block(key, Block::ConnectionStarted(stamp, from, model));
            }
            ItemBody::ModelChange { model, effort } => {
                self.upsert_block(key, Block::ModelChanged(stamp, model, effort));
            }
            ItemBody::Warning { text } => {
                self.upsert_block(key, Block::Warning(stamp, text));
            }
            ItemBody::Error { detail } => {
                self.upsert_block(key, Block::Error(stamp, detail));
            }
            ItemBody::Usage { .. } | ItemBody::ModelRequest => {}
            ItemBody::TurnStarted => self.upsert_block(key, Block::TurnStarted(stamp)),
            ItemBody::TurnEnded { how } => self.upsert_block(key, Block::TurnEnded(stamp, how)),
            ItemBody::LeadMessage {
                message,
                route,
                text,
                attachments,
                question,
                written,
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
                    written,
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
            ItemBody::CannotSee { task, run, what } => self.upsert_block(
                key,
                Block::CannotSee {
                    at: stamp.at,
                    task,
                    run,
                    what,
                },
            ),
            ItemBody::Need { need } => {
                self.upsert_block(key.clone(), Block::Need { item: key, need })
            }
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
                self.upsert_text(key, stamp, format!("{title}\n{ask}"));
            }
            ItemBody::Report { summary, .. } => {
                self.upsert_text(key, stamp, summary);
            }
            ItemBody::Review { verdict } => {
                let text = match verdict {
                    Verdict::Accept => "Accepted".into(),
                    Verdict::SendBack { note, .. } => format!("Sent back: {note}"),
                    Verdict::Discard { reason } => format!("Discarded: {reason}"),
                };
                self.upsert_text(key, stamp, text);
            }
            ItemBody::Progress { note, done } => {
                let text = match done {
                    Some(p) => format!("Progress ({}%): {note}", p.value()),
                    None => note,
                };
                self.upsert_text(key, stamp, text);
            }
            ItemBody::Evidence { summary, .. } => {
                self.upsert_text(key, stamp, summary);
            }
            ItemBody::TaskNote { text, .. } => {
                self.upsert_text(key, stamp, text);
            }
        }
        self.after.resize(self.blocks.len(), after);
    }

    pub fn extend(&mut self, rows: impl IntoIterator<Item = ThreadItem>) {
        for row in rows {
            self.push(row);
        }
    }

    fn upsert_text(&mut self, key: String, at: Stamp, text: String) {
        let item = key.clone();
        self.upsert_block(key, Block::Text { at, item, text });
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
    use crate::id::AgentId;

    fn item(pos: u64, id: &str, body: ItemBody) -> ThreadItem {
        let run = RunId::from_u128(1);
        let key = ThreadKey::run(AgentId::from_u128(1), run);
        NewThreadItem::for_run(
            &key,
            Lease::first(run),
            run,
            id,
            Timestamp::from_millis(pos),
            body,
        )
        .into_stored(Pos(pos), Seq(pos))
    }

    #[test]
    fn a_key_reads_back_whatever_the_call_holds() {
        let agent = AgentId::from_u128(3);
        let run = RunId::from_u128(4);
        for call in [None, Some("toolu_01"), Some("agent:ab12"), Some("a/b:c")] {
            let key = ThreadKey {
                agent,
                run,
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
        assert!(matches!(&view.blocks[0], Block::Text { text, .. } if text == "Hello"));
        let Block::Tool(t) = &view.blocks[1] else {
            panic!()
        };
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
