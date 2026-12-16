use ratatui::text::Line;
use x100_core::fold::ProjectState;
use x100_core::message::ChatTarget;

use super::Ctx;
use crate::page::{ACCENT, DIM, Page, clip, span, spans};

pub fn header(p: &ProjectState, target: ChatTarget, width: usize) -> Line<'static> {
    let conversations = p.conversations();
    let current = conversations
        .iter()
        .enumerate()
        .find(|(_, c)| c.target == target);
    let label = match (target, current) {
        (ChatTarget::New, _) => "New conversation".into(),
        (ChatTarget::Primary, _) if conversations.len() <= 1 => "Primary".into(),
        (_, Some((i, c))) => format!("Chat {}/{} · {}", i + 1, conversations.len(), c.title),
        (ChatTarget::Thread(id), _) => format!("Chat {id}"),
        _ => "Primary".into(),
    };
    let keys = match target {
        ChatTarget::New => " · Ctrl-L back to primary",
        _ if conversations.is_empty() => "",
        _ if conversations.len() == 1 => " · Ctrl-N new conversation",
        _ => " · Ctrl-L next · Ctrl-N new conversation",
    };
    spans(vec![
        span(
            clip(&label, width.saturating_sub(keys.chars().count()).max(18)),
            ACCENT,
        ),
        span(keys, DIM),
    ])
}

pub fn page(c: &Ctx, thread: Option<&crate::thread::ThreadUi>, target: ChatTarget) -> Page {
    if target == ChatTarget::New {
        let mut page = Page::new();
        page.text("Send a message to start a conversation. Tasks are shared across this project.");
        return page;
    }
    let mut page = thread.map_or_else(Page::new, |t| super::thread::timeline(c, t, Some(target)));
    if c.p.chat().is_empty() {
        page.text(
            "Tell the project lead what you want built. Sending your first message starts the work.",
        );
    }
    page
}
