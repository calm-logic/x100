//! The chief's thread and the question awaiting the builder's reply.
use super::Ctx;
use crate::page::{BOLD, Page};

pub fn page(c: &Ctx, thread: Option<&crate::thread::ThreadUi>) -> Page {
    let mut page = thread.map_or_else(Page::new, |t| super::thread::timeline(c, t, true));
    if c.p.chat().is_empty() {
        page.text(
            "Tell the project lead what you want built. Sending your first message starts the work.",
        );
    }
    let cards = x100_client::questions::cards(c.p);
    if let Some(card) = cards.first() {
        page.styled(format!("Decision · 1 of {}", cards.len()), BOLD);
        page.paragraph(&card.numbered(), "", c.width);
        page.text("Answer with an option number or write your own answer.");
    }
    page
}
