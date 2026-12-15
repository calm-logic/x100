use std::collections::HashSet;

use tokio::sync::oneshot;
use x100_core::thread::{ItemBody, ThreadItem};
use x100_core::time::Timestamp;

use super::x100_tool;
use crate::tools::Tool;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Words {
    pub row: String,
    pub text: String,
    pub at: Timestamp,
}

#[derive(Debug, Default)]
pub(crate) struct Prose {
    block: Vec<Words>,
    unfinished: bool,
    called: bool,
    calls: HashSet<String>,
}

impl Prose {
    pub(crate) fn of<'a>(rows: impl IntoIterator<Item = &'a ThreadItem>) -> Self {
        let mut prose = Self::default();
        for row in rows {
            prose.saw(row);
        }
        prose
    }

    pub(super) fn saw(&mut self, row: &ThreadItem) -> Option<Vec<Words>> {
        match &row.body {
            ItemBody::Text { text } => self.wrote(row, text),
            ItemBody::ToolCall { name, .. } if x100_tool(name) == Some(Tool::Wait) => {
                return Some(self.last_block());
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
            self.block.clear();
        }
        self.unfinished = row.streaming;
        if !row.streaming && !text.trim().is_empty() {
            self.block.push(Words {
                row: row.item_id.clone(),
                text: text.to_owned(),
                at: row.at,
            });
        }
    }

    pub(crate) fn last_block(&mut self) -> Vec<Words> {
        let block = std::mem::take(&mut self.block);
        if self.unfinished { Vec::new() } else { block }
    }
}

#[derive(Debug, Default)]
pub(super) struct WaitCalls {
    shown: usize,
    asked: Vec<oneshot::Sender<()>>,
}

impl WaitCalls {
    pub(super) fn shown(&mut self) {
        self.asked.retain(|ask| !ask.is_closed());
        match self.asked.pop() {
            Some(ask) => drop(ask.send(())),
            None => self.shown += 1,
        }
    }

    pub(super) fn asked(&mut self, ask: oneshot::Sender<()>) {
        if self.shown == 0 {
            self.asked.push(ask);
            return;
        }
        self.shown -= 1;
        let _ = ask.send(());
    }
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
        NewThreadItem::for_run(&key, Lease::first(run), run, id, at, body).into_stored(Pos(1))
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
        texts(Prose::of(rows).last_block())
    }

    fn texts(block: Vec<Words>) -> Vec<String> {
        block.into_iter().map(|w| w.text).collect()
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
    fn a_wait_takes_the_block_and_leaves_none_for_the_end() {
        let mut prose = Prose::default();
        assert!(prose.saw(&text("On it.")).is_none());
        assert!(prose.saw(&call("delegate")).is_none());
        let before = prose.saw(&call("wait")).expect("a wait decides");
        assert_eq!(texts(before), ["On it."]);
        assert!(prose.last_block().is_empty(), "taken once");
    }

    #[test]
    fn a_wait_is_answered_once_its_row_is_shown_whichever_comes_first() {
        let mut calls = WaitCalls::default();
        let (late, mut late_shown) = oneshot::channel();
        calls.asked(late);
        assert!(late_shown.try_recv().is_err());
        calls.shown();
        assert!(late_shown.try_recv().is_ok());
        calls.shown();
        let (early, mut early_shown) = oneshot::channel();
        calls.asked(early);
        assert!(early_shown.try_recv().is_ok());
    }
}
