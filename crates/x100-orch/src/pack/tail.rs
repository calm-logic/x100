use std::fmt::Write as _;

use x100_core::fold::ProjectState;
use x100_core::id::AgentId;
use x100_core::thread::{ItemBody, ThreadItem};
use x100_store::ProjectStore;

use super::{RESULT_CHARS, TEXT_CHARS, TRANSCRIPT_ENTRIES, cut};

pub(super) fn transcript_tail(
    store: &ProjectStore,
    state: &ProjectState,
    agent: AgentId,
    room: usize,
) -> String {
    let wanted = TRANSCRIPT_ENTRIES as usize;
    let Ok(mut entries) = store.threads.read_agent_tail(agent, wanted + 1) else {
        return String::new();
    };
    if state.is_lead(agent) {
        entries
            .retain(|entry| Some(entry.after) <= state.seq() && state.shows_narration(entry.after));
    }
    let earlier = (entries.len() > wanted).then(|| entries.remove(0));
    if entries.is_empty() {
        return String::new();
    }
    let (mut out, stopped) = lines_back(&entries, room.saturating_sub(EARLIER.len() + 120));
    if let Some(from) = stopped.or(earlier.as_ref()) {
        if !out.is_empty() {
            out.push('\n');
        }
        let _ = write!(
            out,
            "{EARLIER}thread = {}, before = {}]",
            from.thread,
            from.position.0 + 1
        );
    }
    out
}

const EARLIER: &str = "[earlier entries: read them with `thread`, ";

fn lines_back(entries: &[ThreadItem], room: usize) -> (String, Option<&ThreadItem>) {
    let mut lines: Vec<String> = Vec::new();
    let mut used = 0;
    let mut stopped = None;
    for entry in entries.iter().rev() {
        let Some(line) = entry_line(entry) else {
            continue;
        };
        if used + line.len() + 1 > room {
            stopped = Some(entry);
            break;
        }
        used += line.len() + 1;
        lines.push(line);
    }
    lines.reverse();
    (lines.join("\n"), stopped)
}

fn entry_line(entry: &ThreadItem) -> Option<String> {
    let clip = |s: &str, max: usize| {
        let kept = cut(s, max);
        if kept.len() < s.len() {
            format!("{kept}…")
        } else {
            s.to_owned()
        }
    };
    Some(match &entry.body {
        ItemBody::TurnStarted => "[woken]".to_owned(),
        ItemBody::Text { text } => clip(text, TEXT_CHARS),
        ItemBody::ToolCall { name, input, .. } => {
            format!("> {name} {}", clip(&input.to_string(), RESULT_CHARS))
        }
        ItemBody::ToolResult {
            output, is_error, ..
        } => {
            let mark = if *is_error { "< error: " } else { "< " };
            format!("{mark}{}", clip(output, RESULT_CHARS))
        }
        ItemBody::Command {
            command,
            output,
            is_error,
            ..
        } => {
            let mark = if *is_error { "< error: " } else { "> " };
            let detail = output.as_deref().unwrap_or(command);
            format!("{mark}{}", clip(detail, RESULT_CHARS))
        }
        ItemBody::TurnEnded { how } => format!("[stopped: {how:?}]"),
        ItemBody::ConnectionStarted { model, .. } => {
            format!(
                "[connection {} on {model}]",
                entry.lease.map(|d| d.to_string()).unwrap_or_default()
            )
        }
        ItemBody::ModelChange { model, .. } => format!("[model changed to {model}]"),
        ItemBody::Input { .. }
        | ItemBody::FileChange { .. }
        | ItemBody::Usage { .. }
        | ItemBody::Thinking { .. }
        | ItemBody::SubagentStart { .. }
        | ItemBody::SubagentEnd { .. }
        | ItemBody::Action { .. }
        | ItemBody::Compaction { .. }
        | ItemBody::Warning { .. }
        | ItemBody::Error { .. }
        | ItemBody::CaptureGap { .. }
        | ItemBody::Post { .. }
        | ItemBody::LeadMessage { .. }
        | ItemBody::LeadReport { .. }
        | ItemBody::CannotSee { .. }
        | ItemBody::Need { .. }
        | ItemBody::TaskOpened { .. }
        | ItemBody::Report { .. }
        | ItemBody::Review { .. }
        | ItemBody::Progress { .. }
        | ItemBody::Evidence { .. }
        | ItemBody::TaskNote { .. } => return None,
    })
}
