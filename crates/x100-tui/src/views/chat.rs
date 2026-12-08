use super::Ctx;
use crate::page::Page;

pub fn page(c: &Ctx, thread: Option<&crate::thread::ThreadUi>) -> Page {
    let mut page = thread.map_or_else(Page::new, |t| super::thread::timeline(c, t, true));
    if c.p.chat().is_empty() {
        page.text(
            "Tell the project lead what you want built. Sending your first message starts the work.",
        );
    }
    page
}
