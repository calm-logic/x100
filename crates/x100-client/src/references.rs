use std::ops::Range;

use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, CommentId, EvidenceId, FileId, MessageId, RunId, TaskId};

pub const PREVIEW: &str = "xlk_preview";
const PREFIXES: [&str; 7] = [
    TaskId::PREFIX,
    AgentId::PREFIX,
    CommentId::PREFIX,
    MessageId::PREFIX,
    FileId::PREFIX,
    EvidenceId::PREFIX,
    RunId::PREFIX,
];

pub fn next(text: &str) -> Option<(&str, &str, &str)> {
    const ULID: usize = 26;
    let bytes = text.as_bytes();
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut from = 0;
    while let Some(at) = text[from..].find('_').map(|i| from + i) {
        from = at + 1;
        let Some((start, prefix)) = at
            .checked_sub(3)
            .and_then(|start| Some((start, text.get(start..at)?)))
        else {
            continue;
        };
        let end = if text[start..].starts_with(PREVIEW) {
            start + PREVIEW.len()
        } else if PREFIXES.contains(&prefix) {
            let end = at + 1 + ULID;
            if end > text.len() || !bytes[at + 1..end].iter().all(u8::is_ascii_alphanumeric) {
                continue;
            }
            end
        } else {
            continue;
        };
        if (start > 0 && word(bytes[start - 1])) || (end < text.len() && word(bytes[end])) {
            continue;
        }
        return Some((&text[..start], &text[start..end], &text[end..]));
    }
    None
}

pub fn events(text: &str) -> Vec<Range<usize>> {
    let joins = |c: char| c.is_alphanumeric() || matches!(c, '_' | '/' | '-' | '#' | '&');
    text.match_indices('#')
        .filter_map(|(at, _)| {
            let digits = text[at + 1..]
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(text.len() - at - 1);
            let end = at + 1 + digits;
            let is_apart = !text[..at].chars().next_back().is_some_and(joins)
                && !text[end..].chars().next().is_some_and(joins);
            (digits > 0 && is_apart).then_some(at..end)
        })
        .collect()
}

pub fn hyphenated(text: &str) -> Vec<Range<usize>> {
    let within = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '/');
    let mut found = Vec::new();
    let mut at = 0;
    for word in text.split(|c| !within(c)) {
        let range = at..at + word.len();
        at = range.end + text[range.end..].chars().next().map_or(0, char::len_utf8);
        let is_name = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        if word.contains('-') && word.chars().all(is_name) {
            found.push(range);
        }
    }
    found
}

pub fn task_name(project: &ProjectState, task: TaskId) -> Option<String> {
    let t = project.task(task)?;
    let number = crate::roadmap::task_numbers(project).get(&task).copied()?;
    Some(format!(
        "{} {}",
        crate::roadmap::task_code(number),
        t.task.title
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_event_number_stands_alone_and_a_skill_name_is_joined_by_hyphens() {
        let text = "game-playtest, version 1. Prompted by #2727 and #4391. \
                    Not a/b.md#12, &#39; or #12a; nor read/only-here, Well-known or é-b.";
        let of = |found: Vec<Range<usize>>| -> Vec<&str> {
            found.into_iter().map(|r| &text[r]).collect()
        };
        assert_eq!(of(events(text)), ["#2727", "#4391"]);
        assert_eq!(of(hyphenated(text)), ["game-playtest"]);
    }
}
