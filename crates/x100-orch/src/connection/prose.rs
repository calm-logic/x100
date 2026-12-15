use x100_core::thread::{ItemBody, ThreadItem};

#[derive(Debug, Default)]
pub(super) struct Prose {
    rows: Vec<(String, String)>,
    since: Since,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Since {
    #[default]
    Nothing,
    Called,
    Answered,
}

impl Prose {
    pub(super) fn saw(&mut self, row: &ThreadItem) {
        match &row.body {
            ItemBody::Text { text } if !row.streaming && !text.trim().is_empty() => {
                if self.since != Since::Nothing {
                    *self = Prose::default();
                }
                self.rows.push((row.item_id.clone(), text.clone()));
            }
            ItemBody::ToolCall { .. } | ItemBody::SubagentStart { .. } => self.called(),
            ItemBody::Command { .. } | ItemBody::FileChange { .. } if row.streaming => {
                self.called();
            }
            ItemBody::ToolResult { .. } | ItemBody::SubagentEnd { .. }
                if self.since == Since::Nothing => {}
            ItemBody::ToolResult { .. }
            | ItemBody::SubagentEnd { .. }
            | ItemBody::Command { .. }
            | ItemBody::FileChange { .. } => self.since = Since::Answered,
            _ => {}
        }
    }

    fn called(&mut self) {
        self.since = self.since.max(Since::Called);
    }

    pub(super) fn last_words(self) -> Vec<(String, String)> {
        match self.since {
            Since::Nothing => self.rows,
            Since::Called | Since::Answered => Vec::new(),
        }
    }

    pub(super) fn take_before_a_wait(&mut self) -> Vec<(String, String)> {
        match self.since {
            Since::Nothing | Since::Called => std::mem::take(self).rows,
            Since::Answered => Vec::new(),
        }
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

    fn call() -> ThreadItem {
        row(
            "call",
            ItemBody::ToolCall {
                call: "c".into(),
                name: "task".into(),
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

    fn after(rows: Vec<ThreadItem>) -> Prose {
        let mut prose = Prose::default();
        for row in &rows {
            prose.saw(row);
        }
        prose
    }

    fn texts(rows: Vec<(String, String)>) -> Vec<String> {
        rows.into_iter().map(|(_, text)| text).collect()
    }

    #[test]
    fn the_words_no_call_followed_are_the_last_ones() {
        let both = after(vec![text("One."), text("Two.")]);
        assert_eq!(texts(both.last_words()), ["One.", "Two."]);
        let between = after(vec![text("Looking."), call(), result()]);
        assert!(between.last_words().is_empty());
        let found = after(vec![text("Looking."), call(), result(), text("Found.")]);
        assert_eq!(texts(found.last_words()), ["Found."]);
    }

    #[test]
    fn an_answer_to_an_earlier_call_that_comes_late_leaves_the_last_words_last() {
        let late = after(vec![call(), text("Found."), result()]);
        assert_eq!(texts(late.last_words()), ["Found."]);
    }

    #[test]
    fn a_streamed_text_counts_once_when_it_is_whole_and_thinking_never_counts() {
        let mut part = text("Fou");
        part.streaming = true;
        let thought = row("t", ItemBody::Thinking { text: "Hm.".into() });
        let prose = after(vec![part, text("Found."), thought]);
        assert_eq!(texts(prose.last_words()), ["Found."]);
    }

    #[test]
    fn words_sent_with_the_wait_are_final_and_words_a_tool_answered_after_are_not() {
        let mut with_others = after(vec![text("On it."), call()]);
        assert_eq!(texts(with_others.take_before_a_wait()), ["On it."]);
        assert!(with_others.take_before_a_wait().is_empty(), "taken once");
        let mut between = after(vec![text("Looking."), call(), result()]);
        assert!(between.take_before_a_wait().is_empty());
    }
}
