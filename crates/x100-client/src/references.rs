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

pub fn task_name(project: &ProjectState, task: TaskId) -> Option<String> {
    let t = project.task(task)?;
    let number = crate::roadmap::task_numbers(project).get(&task).copied()?;
    Some(format!(
        "{} {}",
        crate::roadmap::task_code(number),
        t.task.title
    ))
}
