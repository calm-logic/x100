use std::collections::HashSet;

use x100_core::event::Seq;
use x100_core::thread::{ItemBody, ThreadItem};
use x100_core::time::Timestamp;

use super::x100_tool;
use crate::tools::Tool;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Words {
    pub row: String,
    pub text: String,
    pub at: Timestamp,
    pub stored: Seq,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Block {
    pub words: Vec<Words>,
    pub waits_before: Option<usize>,
}

#[derive(Debug, Default)]
pub(crate) struct Prose {
    words: Vec<Words>,
    unfinished: bool,
    called: bool,
    calls: HashSet<String>,
    waits: usize,
}

impl Prose {
    pub(super) fn saw(&mut self, row: &ThreadItem) -> Option<Block> {
        match &row.body {
            ItemBody::Text { text } => self.wrote(row, text),
            ItemBody::ToolCall { name, .. } if x100_tool(name) == Some(Tool::Wait) => {
                let before = self.cut_off();
                self.waits += 1;
                return Some(before);
            }
            ItemBody::ToolCall { .. }
            | ItemBody::SubagentStart { .. }
            | ItemBody::Command { .. }
            | ItemBody::FileChange { .. } => {
                self.called |= self.calls.insert(row.item_id.clone());
            }
            _ => {}
        }
        None
    }

    fn wrote(&mut self, row: &ThreadItem, text: &str) {
        if std::mem::take(&mut self.called) {
            self.words.clear();
        }
        self.unfinished = row.streaming;
        if !row.streaming && !text.trim().is_empty() {
            self.words.push(Words {
                row: row.item_id.clone(),
                text: text.to_owned(),
                at: row.at,
                stored: row.after,
            });
        }
    }

    pub(super) fn ended(&mut self) -> Block {
        Block {
            waits_before: None,
            ..self.cut_off()
        }
    }

    pub(super) fn cut_off(&mut self) -> Block {
        let words = std::mem::take(&mut self.words);
        Block {
            words: if self.unfinished { Vec::new() } else { words },
            waits_before: Some(self.waits),
        }
    }
}

pub(crate) fn cut_off_after(rows: &[ThreadItem]) -> Vec<Block> {
    let mut prose = Prose::default();
    let mut blocks: Vec<Block> = rows.iter().filter_map(|row| prose.saw(row)).collect();
    blocks.push(prose.cut_off());
    blocks.retain(|b| !b.words.is_empty());
    blocks
}

#[cfg(test)]
mod tests {
    use x100_core::id::{AgentId, RunId};
    use x100_core::run::Lease;
    use x100_core::thread::{NewThreadItem, Pos, ThreadKey};
    use x100_core::time::Timestamp;

    use super::*;

    fn row(id: &str, body: ItemBody) -> ThreadItem {
        let run = RunId::from_u128(1);
        let key = ThreadKey::run(AgentId::from_u128(1), run);
        let at = Timestamp::from_millis(1);
        NewThreadItem::for_run(&key, Lease::first(run), run, id, at, body)
            .into_stored(Pos(1), Seq(1))
    }

    fn text(words: &str) -> ThreadItem {
        row(words, ItemBody::Text { text: words.into() })
    }

    fn call(name: &str) -> ThreadItem {
        row(
            name,
            ItemBody::ToolCall {
                call: "c".into(),
                name: format!("mcp__x100__{name}"),
                input: serde_json::Value::Null,
            },
        )
    }

    fn result() -> ThreadItem {
        row(
            "result",
            ItemBody::ToolResult {
                call: "c".into(),
                output: String::new(),
                is_error: false,
            },
        )
    }

    fn command(streaming: bool) -> ThreadItem {
        let mut ran = row(
            "command",
            ItemBody::Command {
                call: "c".into(),
                command: "ls".into(),
                cwd: None,
                output: None,
                exit_code: None,
                is_error: false,
            },
        );
        ran.streaming = streaming;
        ran
    }

    fn last(rows: &[ThreadItem]) -> Vec<String> {
        cut_off_after(rows).pop().map_or_else(Vec::new, texts)
    }

    fn texts(block: Block) -> Vec<String> {
        block.words.into_iter().map(|w| w.text).collect()
    }

    #[test]
    fn the_last_block_is_the_text_no_call_stands_between_whatever_came_after_it() {
        assert_eq!(last(&[text("One."), text("Two.")]), ["One.", "Two."]);
        assert_eq!(last(&[text("Blue."), call("task"), result()]), ["Blue."]);
        let moved_on = [text("Looking."), call("task"), result(), text("Found.")];
        assert_eq!(last(&moved_on), ["Found."]);
    }

    #[test]
    fn an_answer_to_an_earlier_call_that_comes_late_splits_nothing() {
        assert_eq!(
            last(&[call("task"), text("One."), result(), text("Two.")]),
            ["One.", "Two."]
        );
        assert_eq!(
            last(&[command(true), text("One."), command(false), text("Two.")]),
            ["One.", "Two."]
        );
        assert_eq!(
            last(&[text("One."), command(false), text("Two.")]),
            ["Two."]
        );
    }

    #[test]
    fn a_block_counts_when_it_is_whole_and_thinking_never_does() {
        let mut part = text("Fou");
        part.streaming = true;
        assert!(last(&[text("One."), part.clone()]).is_empty());
        let thought = row("t", ItemBody::Thinking { text: "Hm.".into() });
        assert_eq!(last(&[part, text("Found."), thought]), ["Found."]);
    }

    #[test]
    fn a_wait_takes_the_block_and_says_how_many_came_before_it() {
        let mut prose = Prose::default();
        assert!(prose.saw(&text("On it.")).is_none());
        assert!(prose.saw(&call("delegate")).is_none());
        let before = prose.saw(&call("wait")).expect("a wait decides");
        assert_eq!(before.waits_before, Some(0));
        assert_eq!(texts(before), ["On it."]);
        let after = prose.cut_off();
        assert_eq!((after.words.len(), after.waits_before), (0, Some(1)));
        assert_eq!(prose.ended().waits_before, None);
    }

    #[test]
    fn a_cut_off_turn_has_the_block_before_each_wait_and_the_last_one() {
        let rows = [
            text("One."),
            call("wait"),
            text("Two."),
            result(),
            text("Three."),
        ];
        let blocks = cut_off_after(&rows);
        assert_eq!(
            blocks.iter().map(|b| b.waits_before).collect::<Vec<_>>(),
            [Some(0), Some(1)]
        );
        assert_eq!(
            blocks.into_iter().map(texts).collect::<Vec<_>>(),
            [vec!["One."], vec!["Two.", "Three."]]
        );
    }
}
