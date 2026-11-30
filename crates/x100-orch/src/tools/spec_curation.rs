//! Curation advice belongs in the tool result, without refusing or changing the chief's text.

use x100_core::tool::ToolCall;

pub(super) fn warning(call: &ToolCall) -> Option<&'static str> {
    let found = match call {
        ToolCall::WriteSpec { body, .. } => contains_work_notes(body),
        ToolCall::UpsertSpec {
            title,
            body,
            category,
            subcategory,
            ..
        } => {
            contains_work_notes(body)
                || [
                    title.as_str(),
                    category.as_str(),
                    subcategory.as_deref().unwrap_or(""),
                ]
                .into_iter()
                .any(|heading| contains_work_notes(&format!("# {heading}")))
        }
        _ => false,
    };
    found.then_some("Specs say what the project is and must do. Keep open work, build status, landing dates and verification notes on tasks; remove those notes from the specification.")
}

fn contains_work_notes(text: &str) -> bool {
    text.lines().any(|line| {
        let bulleted = line.trim_start().starts_with(['-', '*', '+']);
        let heading = line.trim_start().starts_with('#');
        let plain: String = line
            .chars()
            .filter(|c| !matches!(c, '*' | '`' | '_'))
            .collect();
        let lower = plain.to_lowercase();
        let mut line = lower.trim().trim_start_matches(['#', '-', ' ', '\t']);
        // A code or a numbered marker identifies the item, rather than its subject.
        if let Some((first, rest)) = line.split_once(char::is_whitespace)
            && first.chars().any(|c| c.is_ascii_digit())
            && ((first.starts_with(char::is_alphabetic) && first.contains('-'))
                || first.ends_with(['.', ')']))
        {
            line = rest.trim_start();
        }
        if starts_word(line, "decided") || starts_word(line, "proposed") {
            return false;
        }
        // A bullet that opens with a progress word is a note on the work, such as "- Pending
        // review on the storage engine", not a requirement that happens to start with it.
        let bullet = bulleted;
        let progress = bullet
            && [
                "pending", "open", "next", "later", "todo", "planned", "backlog", "future",
            ]
            .into_iter()
            .any(|word| starts_word(line.trim_start_matches(['*', '+']).trim_start(), word));
        let label = |word: &str| {
            !(word == "open" && starts_word(line, "open source"))
                && (line == word
                    || line.strip_prefix(word).is_some_and(|rest| {
                        rest.starts_with([':', '.'])
                            || (heading && rest.starts_with(char::is_whitespace))
                    }))
        };
        [
            "open",
            "next",
            "later",
            "todo",
            "pending",
            "future",
            "planned",
            "backlog",
            "ideas",
            "questions",
            "status",
            "evidence",
        ]
        .into_iter()
        .any(label)
            || progress
            || line.contains("state of the build")
            || [
                "not built",
                "not done",
                "not-done",
                "not implemented",
                "undecided",
                "to be decided",
                "built, fake harness only",
                "working (real model)",
                "(after v1)",
            ]
            .into_iter()
            .any(|mark| line.contains(mark))
            || starts_word(line, "partial")
            || ((starts_word(line, "built")
                || starts_word(line, "as built")
                || line.contains("landed"))
                && has_date(line))
    })
}

fn starts_word(line: &str, word: &str) -> bool {
    line.strip_prefix(word)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(|c: char| !c.is_alphanumeric()))
}

fn has_date(line: &str) -> bool {
    line.as_bytes().windows(10).any(|date| {
        date[4] == b'-'
            && date[7] == b'-'
            && date
                .iter()
                .enumerate()
                .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
    })
}
