use gpui::{AnyElement, Context, ScrollHandle, SharedString, div, prelude::*};
use x100_core::spec;

use crate::markdown::{Markdown, OnRef};
use crate::theme;
use crate::zoom::px;

pub struct Document {
    markdown: Markdown,
    scroll: ScrollHandle,
    at: Option<usize>,
    unscrolled: bool,
}

impl Document {
    pub fn new(markdown: Markdown) -> Self {
        Self {
            markdown,
            scroll: ScrollHandle::new(),
            at: None,
            unscrolled: false,
        }
    }

    pub fn markdown(&self) -> &Markdown {
        &self.markdown
    }

    pub fn replace(&mut self, markdown: Markdown) {
        self.markdown = markdown;
        self.at = None;
        self.unscrolled = false;
    }

    pub fn turn_to(&mut self, text: &str, heading: &str) -> bool {
        self.at =
            spec::heading_index(text, heading).and_then(|nth| self.markdown.heading_block(nth));
        self.unscrolled = self.at.is_some();
        self.unscrolled
    }

    fn scroll_to_heading<V: 'static>(&mut self, cx: &mut Context<V>) {
        let Some(block) = self.at.filter(|_| self.unscrolled) else {
            return;
        };
        if self.scroll.bounds().size.height <= gpui::px(0.) {
            let view = cx.entity();
            return cx.defer(move |cx| view.update(cx, |_, cx| cx.notify()));
        }
        self.scroll.scroll_to_top_of_item(block);
        self.unscrolled = false;
    }

    pub fn draw<V: 'static>(&mut self, on_ref: OnRef, cx: &mut Context<V>) -> AnyElement {
        self.scroll_to_heading(cx);
        let blocks = self
            .markdown
            .render_blocks(&SharedString::from("file-md"), on_ref);
        let at = self.at;
        let marked = blocks.into_iter().enumerate().map(|(i, block)| {
            if Some(i) != at {
                return block;
            }
            div()
                .debug_selector(|| "file-heading".into())
                .child(block)
                .into_any_element()
        });
        div()
            .id("file-markdown")
            .debug_selector(|| "file-markdown".into())
            .track_scroll(&self.scroll)
            .size_full()
            .overflow_y_scroll()
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .text_size(px(theme::TEXT))
            .text_color(theme::body())
            .children(marked)
            .into_any_element()
    }
}
