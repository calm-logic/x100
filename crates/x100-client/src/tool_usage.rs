use x100_core::id::AgentId;
use x100_core::tool_usage::{CallRow, Row, ToolUsage};

use crate::words;

pub const ESTIMATE: &str = "Sizes are estimates, about 4 characters a token.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Name,
    Calls,
    Result,
    Carried,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sort {
    pub column: Column,
    pub descending: bool,
}

impl Default for Sort {
    fn default() -> Self {
        Self {
            column: Column::Carried,
            descending: true,
        }
    }
}

impl Sort {
    pub fn pressed(self, column: Column) -> Sort {
        if self.column == column {
            return Sort {
                descending: !self.descending,
                ..self
            };
        }
        Sort {
            column,
            descending: column != Column::Name,
        }
    }

    pub fn arrow(self, column: Column) -> &'static str {
        match (self.column == column, self.descending) {
            (false, _) => "",
            (true, true) => " ↓",
            (true, false) => " ↑",
        }
    }
}

pub fn sorted(rows: &[Row], sort: Sort) -> Vec<&Row> {
    let mut rows: Vec<&Row> = rows.iter().collect();
    rows.sort_by(|a, b| {
        let by = match sort.column {
            Column::Name => a.name.cmp(&b.name),
            Column::Calls => a.calls.cmp(&b.calls),
            Column::Result => a.result_tokens.cmp(&b.result_tokens),
            Column::Carried => a.carried_tokens.cmp(&b.carried_tokens),
        };
        let by = if sort.descending { by.reverse() } else { by };
        by.then_with(|| a.name.cmp(&b.name))
    });
    rows
}

pub fn share(tokens: u64, of: u64) -> String {
    if of == 0 {
        return "–".into();
    }
    let tenths = u128::from(tokens) * 1000 / u128::from(of);
    match tenths {
        0 if tokens > 0 => "<0.1%".into(),
        _ => format!("{}.{}%", tenths / 10, tenths % 10),
    }
}

pub fn call_label(call: &CallRow) -> String {
    if call.program.is_some() && !call.shown.is_empty() {
        return call.shown.clone();
    }
    format!("{} {}", call.tool, call.shown).trim().to_owned()
}

pub fn thread_link(call: &CallRow) -> String {
    format!("{}#{}", call.thread, call.position.0)
}

fn tokens(n: u64) -> String {
    words::tokens(n)
}

fn row_line(row: &Row, input: u64, trimmed: bool) -> String {
    let piped = if trimmed {
        format!(" {} |", row.trimmed)
    } else {
        String::new()
    };
    format!(
        "| {} | {} | {} | {} | {} |{piped}\n",
        row.name,
        row.calls,
        tokens(row.result_tokens),
        tokens(row.carried_tokens),
        share(row.carried_tokens, input),
    )
}

fn rows_table(out: &mut String, first: &str, rows: &[Row], input: u64, trimmed: bool) {
    let (head, rule) = if trimmed {
        (" piped to head or tail |", "---:|")
    } else {
        ("", "")
    };
    out.push_str(&format!(
        "| {first} | calls | result tokens | carried tokens | share of input |{head}\n\
         |---|---:|---:|---:|---:|{rule}\n"
    ));
    for row in rows {
        out.push_str(&row_line(row, input, trimmed));
    }
}

pub fn table(usage: &ToolUsage, agent_name: &dyn Fn(AgentId) -> String) -> String {
    let input = usage.input_tokens;
    let total = &usage.total;
    let mut out = format!(
        "Where input tokens go, by tool. {} calls returned {} tokens; later requests carried \
         them for {} tokens, {} of the {} input tokens. {ESTIMATE} A result is carried by every \
         later request of its conversation until the conversation is compacted.\n\n",
        total.calls,
        tokens(total.result_tokens),
        tokens(total.carried_tokens),
        share(total.carried_tokens, input),
        tokens(input),
    );
    rows_table(&mut out, "tool", &usage.by_tool, input, false);
    out.push('\n');
    rows_table(&mut out, "shell program", &usage.by_program, input, true);
    out.push_str("\nMost carried calls:\n\n");
    out.push_str("| agent | when | call | result tokens | carried tokens | thread |\n|---|---|---|---:|---:|---|\n");
    for call in &usage.top_calls {
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} |\n",
            agent_name(call.agent),
            words::moment(call.at),
            call_label(call).replace('|', "\\|"),
            tokens(call.result_tokens),
            tokens(call.carried_tokens),
            thread_link(call),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use x100_core::thread::Pos;
    use x100_core::time::Timestamp;

    use super::*;

    fn row(name: &str, calls: u64, result: u64, carried: u64) -> Row {
        Row {
            name: name.into(),
            calls,
            result_tokens: result,
            carried_tokens: carried,
            trimmed: 0,
        }
    }

    fn rows() -> Vec<Row> {
        vec![
            row("b", 2, 50, 500),
            row("a", 9, 10, 900),
            row("c", 2, 70, 100),
        ]
    }

    fn names(rows: Vec<&Row>) -> String {
        rows.iter().map(|r| r.name.as_str()).collect()
    }

    #[test]
    fn rows_sort_by_the_pressed_column_and_flip_when_pressed_again() {
        let rows = rows();
        let sort = Sort::default();
        assert_eq!(names(sorted(&rows, sort)), "abc");
        let by_calls = sort.pressed(Column::Calls);
        assert_eq!(names(sorted(&rows, by_calls)), "abc");
        assert_eq!(names(sorted(&rows, by_calls.pressed(Column::Calls))), "bca");
        let by_result = sort.pressed(Column::Result);
        assert_eq!(names(sorted(&rows, by_result)), "cba");
        let by_name = sort.pressed(Column::Name);
        assert_eq!(names(sorted(&rows, by_name)), "abc");
        assert_eq!(names(sorted(&rows, by_name.pressed(Column::Name))), "cba");
        assert_eq!(by_name.arrow(Column::Name), " ↑");
        assert_eq!(by_name.arrow(Column::Calls), "");
    }

    #[test]
    fn a_share_reads_to_a_tenth_of_a_percent_and_says_when_there_is_no_input() {
        assert_eq!(share(500, 1000), "50.0%");
        assert_eq!(share(1, 3), "33.3%");
        assert_eq!(share(1, 100_000), "<0.1%");
        assert_eq!(share(0, 100), "0.0%");
        assert_eq!(share(5, 0), "–");
        assert_eq!(share(u64::MAX, u64::MAX), "100.0%");
    }

    #[test]
    fn the_table_reads_the_same_numbers_the_view_shows() {
        let call = CallRow {
            agent: AgentId::from_u128(1),
            thread: "t".into(),
            position: Pos(7),
            call: "toolu_7".into(),
            at: Timestamp::from_millis(1_796_083_200_000),
            tool: "Bash".into(),
            program: Some("cargo".into()),
            trimmed: true,
            shown: "cargo test | tail -5".into(),
            input_tokens: 5,
            result_tokens: 1200,
            answered: true,
            carried_requests: 3,
            carried_tokens: 3600,
        };
        let usage = ToolUsage {
            input_tokens: 36_000,
            total: row("all", 1, 1200, 3600),
            by_tool: vec![row("Bash", 1, 1200, 3600)],
            by_program: vec![Row {
                trimmed: 1,
                ..row("cargo", 1, 1200, 3600)
            }],
            top_calls: vec![call],
        };
        let text = table(&usage, &|_| "Ada".into());
        assert!(
            text.contains("| Bash | 1 | 1.2k | 3.6k | 10.0% |\n"),
            "{text}"
        );
        assert!(
            text.contains("| cargo | 1 | 1.2k | 3.6k | 10.0% | 1 |\n"),
            "{text}"
        );
        assert!(
            text.contains(
                "| Ada | 1 Dec 00:00:00 | cargo test \\| tail -5 | 1.2k | 3.6k | t#7 |\n"
            ),
            "{text}"
        );
    }
}
