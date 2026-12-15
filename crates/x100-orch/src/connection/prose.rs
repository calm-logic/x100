use std::collections::HashSet;

use x100_core::event::Seq;
use x100_core::fold::{LeadWait, LeadWaitCame};
use x100_core::thread::{ItemBody, ThreadItem};
use x100_core::time::Timestamp;
use x100_core::tool::ToolCall;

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
    pub earlier: Vec<Vec<Words>>,
    pub waits_before: Option<usize>,
}

#[derive(Debug)]
struct WaitRow {
    id: String,
    call: Option<ToolCall>,
    late: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Prose {
    words: Vec<Words>,
    earlier: Vec<Vec<Words>>,
    unfinished: bool,
    called: bool,
    calls: HashSet<String>,
    open: Option<WaitRow>,
    waits: usize,
}

impl Prose {
    pub(super) fn waits_open(&self) -> bool {
        self.open.is_some()
    }

    pub(super) fn asks_for_the_waits(&self, row: &ThreadItem) -> bool {
        self.open.is_some() || is_wait(&row.body)
    }

    pub(super) fn saw(&mut self, row: &ThreadItem, waits: &[LeadWait]) -> Option<Block> {
        match &row.body {
            ItemBody::Text { text } => {
                let before = self.paired(waits);
                self.open = None;
                self.wrote(row, text);
                before
            }
            ItemBody::ToolResult { call, is_error, .. } => self.answered(call, *is_error, waits),
            ItemBody::ToolCall { call, input, .. } if is_wait(&row.body) => {
                let before = self.paired(waits);
                self.called |= self.calls.insert(row.item_id.clone());
                self.open = Some(WaitRow {
                    id: call.clone(),
                    call: Tool::Wait.parse(input.clone()).ok(),
                    late: false,
                });
                let known = self.same_call(waits);
                let late = known.is_some_and(|n| waits[n].came != LeadWaitCame::Refused);
                if let Some(open) = &mut self.open {
                    open.late = late;
                }
                before
            }
            ItemBody::ToolCall { .. }
            | ItemBody::SubagentStart { .. }
            | ItemBody::Command { .. }
            | ItemBody::FileChange { .. } => {
                self.called |= self.calls.insert(row.item_id.clone());
                None
            }
            _ => None,
        }
    }

    pub(super) fn waited(&mut self, waits: &[LeadWait]) -> Option<Block> {
        self.open.as_ref().filter(|w| !w.late)?;
        self.paired(waits)
    }

    fn paired(&mut self, waits: &[LeadWait]) -> Option<Block> {
        let n = self.same_call(waits)?;
        self.took(n, waits[n].came)
    }

    fn same_call(&self, waits: &[LeadWait]) -> Option<usize> {
        let call = self.open.as_ref()?.call.as_ref()?;
        let mut later = waits.iter().enumerate().skip(self.waits);
        later.find(|(_, w)| w.call == *call).map(|(n, _)| n)
    }

    fn answered(&mut self, call: &str, is_error: bool, waits: &[LeadWait]) -> Option<Block> {
        self.open.as_ref().filter(|w| w.id == call)?;
        if is_error {
            let refused = self.same_call(waits);
            if let Some(n) = refused.filter(|n| waits[*n].came == LeadWaitCame::Refused) {
                self.waits = n + 1;
            }
            self.open = None;
            return None;
        }
        if let Some(block) = self.paired(waits) {
            return Some(block);
        }
        self.open.as_ref()?;
        let carried_out =
            |w: &LeadWait| matches!(w.came, LeadWaitCame::Held | LeadWaitCame::Observed);
        let mut later = waits.iter().enumerate().skip(self.waits);
        let (n, wait) = later.find(|(_, w)| carried_out(w))?;
        self.took(n, wait.came)
    }

    fn took(&mut self, n: usize, came: LeadWaitCame) -> Option<Block> {
        if came == LeadWaitCame::Pending {
            return None;
        }
        self.open = None;
        self.waits = n;
        let before = (came == LeadWaitCame::Held).then(|| self.cut_off());
        self.waits = n + 1;
        before
    }

    fn wrote(&mut self, row: &ThreadItem, text: &str) {
        if std::mem::take(&mut self.called) && !self.words.is_empty() {
            self.earlier.push(std::mem::take(&mut self.words));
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

    pub(super) fn ended(&mut self, waits: &[LeadWait]) -> Block {
        if let Some(block) = self.paired(waits) {
            return block;
        }
        Block {
            waits_before: None,
            ..self.cut_off()
        }
    }

    pub(super) fn cut_off(&mut self) -> Block {
        let words = std::mem::take(&mut self.words);
        Block {
            words: if self.unfinished { Vec::new() } else { words },
            earlier: std::mem::take(&mut self.earlier),
            waits_before: Some(self.waits),
        }
    }
}

fn is_wait(body: &ItemBody) -> bool {
    matches!(body, ItemBody::ToolCall { name, .. } if x100_tool(name) == Some(Tool::Wait))
}

pub(crate) fn cut_off_after(rows: &[ThreadItem], waits: &[LeadWait]) -> Vec<Block> {
    let mut prose = Prose::default();
    let mut blocks: Vec<Block> = rows
        .iter()
        .filter_map(|row| prose.saw(row, waits))
        .collect();
    blocks.extend(prose.paired(waits));
    blocks.push(prose.cut_off());
    blocks.retain(|b| !b.words.is_empty());
    blocks
}

#[cfg(test)]
mod tests {
    use x100_core::id::{AgentId, RunId, TaskId};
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

    fn wait(n: u128) -> ThreadItem {
        let input = serde_json::json!({
            "task": TaskId::from_u128(n),
            "progress": { "note": "With Tech.", "done": 10 },
        });
        let body = ItemBody::ToolCall {
            call: format!("wait-{n}"),
            name: "mcp__x100__wait".into(),
            input,
        };
        row(&format!("wait-{n}"), body)
    }

    fn waited(n: u128, is_error: bool) -> ThreadItem {
        let body = ItemBody::ToolResult {
            call: format!("wait-{n}"),
            output: String::new(),
            is_error,
        };
        row(&format!("waited-{n}"), body)
    }

    fn carried_out(n: u128, held: bool) -> LeadWait {
        match held {
            true => came(n, LeadWaitCame::Held),
            false => came(n, LeadWaitCame::Observed),
        }
    }

    fn came(n: u128, came: LeadWaitCame) -> LeadWait {
        let ItemBody::ToolCall { input, .. } = wait(n).body else {
            unreachable!()
        };
        LeadWait {
            call: Tool::Wait.parse(input).expect("a wait"),
            came,
        }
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
        cut_off_after(rows, &[]).pop().map_or_else(Vec::new, texts)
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
    fn a_held_wait_takes_the_block_and_says_how_many_came_before_it() {
        let mut prose = Prose::default();
        let held = [carried_out(1, true)];
        assert!(prose.saw(&text("On it."), &[]).is_none());
        assert!(prose.saw(&call("delegate"), &[]).is_none());
        assert!(prose.saw(&wait(1), &[]).is_none(), "not carried out yet");
        let before = prose.waited(&held).expect("a held wait decides");
        assert_eq!(before.waits_before, Some(0));
        assert_eq!(texts(before), ["On it."]);
        assert!(prose.saw(&waited(1, false), &held).is_none(), "once");
        let after = prose.cut_off();
        assert_eq!((after.words.len(), after.waits_before), (0, Some(1)));
        assert_eq!(prose.ended(&held).waits_before, None);
    }

    #[test]
    fn a_wait_that_was_refused_or_only_observed_takes_nothing() {
        let rows = [
            text("Checking."),
            wait(1),
            waited(1, true),
            text("Looking."),
            wait(2),
            waited(2, false),
            text("Found."),
        ];
        let blocks = cut_off_after(&rows, &[carried_out(2, false)]);
        let blocks: Vec<_> = blocks
            .into_iter()
            .map(|b| (b.waits_before, texts(b)))
            .collect();
        assert_eq!(blocks, [(Some(1), vec!["Found.".to_owned()])]);
    }

    #[test]
    fn a_refused_wait_moves_no_later_wait_that_is_seen_late() {
        let held = [carried_out(2, true), carried_out(3, true)];
        let rows = [
            text("One."),
            wait(1),
            waited(1, true),
            text("Two."),
            wait(2),
            waited(2, false),
            text("Three."),
            wait(3),
        ];
        let blocks = cut_off_after(&rows, &held);
        let blocks: Vec<_> = blocks
            .into_iter()
            .map(|b| (b.waits_before, texts(b)))
            .collect();
        assert_eq!(
            blocks,
            [
                (Some(0), vec!["Two.".to_owned()]),
                (Some(1), vec!["Three.".to_owned()])
            ]
        );
    }

    #[test]
    fn the_blocks_a_later_one_replaced_are_kept_until_a_wait_takes_them() {
        let rows = [text("One."), call("task"), result(), text("Two.")];
        let mut prose = Prose::default();
        for row in &rows {
            prose.saw(row, &[]);
        }
        let block = prose.cut_off();
        let earlier: Vec<&str> = block.earlier[0].iter().map(|w| w.text.as_str()).collect();
        assert_eq!(earlier, ["One."]);
        assert_eq!(texts(block), ["Two."]);
        assert!(prose.cut_off().earlier.is_empty());
    }

    fn again(mut row: ThreadItem) -> ThreadItem {
        row.item_id = format!("again-{}", row.item_id);
        if let ItemBody::ToolCall { call, .. } | ItemBody::ToolResult { call, .. } = &mut row.body {
            *call = format!("again-{call}");
        }
        row
    }

    fn told(blocks: Vec<Block>) -> Vec<(Option<usize>, Vec<String>)> {
        let whole = blocks.into_iter().filter(|b| !b.words.is_empty());
        whole.map(|b| (b.waits_before, texts(b))).collect()
    }

    fn live(rows: &[(ThreadItem, &[LeadWait])]) -> (Vec<Block>, Block) {
        let mut prose = Prose::default();
        let mut blocks = Vec::new();
        for (row, waits) in rows {
            blocks.extend(prose.saw(row, waits));
            blocks.extend(prose.waited(waits));
        }
        (blocks, prose.ended(rows.last().unwrap().1))
    }

    fn retried() -> [ThreadItem; 6] {
        [
            text("Checking."),
            wait(1),
            waited(1, true),
            text("Answer."),
            again(wait(1)),
            again(waited(1, false)),
        ]
    }

    #[test]
    fn a_retried_wait_gives_the_same_words_live_and_replayed_however_late_its_rows_come() {
        let answer = vec!["Answer.".to_owned()];
        let only_in_the_harness = vec![came(1, LeadWaitCame::Held)];
        let refused_by_x100 = vec![came(1, LeadWaitCame::Refused), came(1, LeadWaitCame::Held)];
        for (log, n) in [(only_in_the_harness, 0), (refused_by_x100, 1)] {
            let want = [(Some(n), answer.clone())];
            for rows in [&retried()[..], &retried()[..5]] {
                assert_eq!(told(cut_off_after(rows, &log)), want);
                let late: Vec<_> = rows.iter().map(|r| (r.clone(), &log[..])).collect();
                let (mut blocks, last) = live(&late);
                let answered = rows.len() == 6;
                assert_eq!(told(blocks.clone()).len(), usize::from(answered));
                blocks.push(last);
                assert_eq!(told(blocks), want);
            }
        }
    }

    #[test]
    fn a_wait_whose_row_came_first_is_taken_as_soon_as_it_is_held() {
        let [checking, refused, error, answer, asked, _] = retried();
        let held = [came(1, LeadWaitCame::Held)];
        let mut prose = Prose::default();
        for row in [checking, refused, error, answer, asked] {
            assert!(prose.saw(&row, &[]).is_none());
        }
        let pending = [came(1, LeadWaitCame::Pending)];
        assert!(prose.waited(&pending).is_none(), "not carried out yet");
        assert_eq!(texts(prose.waited(&held).expect("held")), ["Answer."]);
    }

    #[test]
    fn a_wait_whose_call_is_not_shown_whole_counts_when_it_is_answered() {
        let mut bare = wait(1);
        if let ItemBody::ToolCall { input, .. } = &mut bare.body {
            *input = serde_json::Value::Null;
        }
        let held = [carried_out(1, true)];
        let mut prose = Prose::default();
        prose.saw(&text("On it."), &held);
        assert!(prose.saw(&bare, &held).is_none());
        let before = prose.saw(&waited(1, false), &held).expect("it was held");
        assert_eq!(
            (before.waits_before, texts(before)),
            (Some(0), vec!["On it.".to_owned()])
        );
    }
}
