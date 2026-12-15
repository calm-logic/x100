use crate::zoom::px;
use gpui::{AnyElement, Context, div, prelude::*};
use x100_client::thread_view::Notices;

use super::ThreadPane;
use super::draw::chevron;
use crate::{select, theme, widgets};

impl ThreadPane {
    pub(super) fn notices(
        &self,
        i: usize,
        key: &str,
        notices: &Notices,
        open: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let place = format!("{}-{i}", self.place());
        let k = key.to_owned();
        let head = widgets::clickable_active(format!("notices-{i}"), open)
            .debug_selector({
                let place = place.clone();
                move || format!("notices-head-{place}")
            })
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .text_color(theme::muted())
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(&k, cx)))
            .child(
                div()
                    .debug_selector({
                        let place = place.clone();
                        move || format!("notices-line-{place}")
                    })
                    .flex_initial()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(select::label(notices.line())),
            )
            .child(chevron(open));
        let details = if open { notices.words() } else { vec![] };
        let block = notice_block(&place, theme::muted()).child(head).children(
            details.into_iter().enumerate().map(|(n, words)| {
                let selector = format!("notices-detail-{place}-{n}");
                div()
                    .debug_selector(move || selector)
                    .min_w_0()
                    .child(select::text(words))
            }),
        );
        at_left(block)
    }
}

fn notice_block(place: &str, colour: gpui::Rgba) -> gpui::Div {
    let selector = format!("notice-{place}");
    div()
        .debug_selector(move || selector)
        .flex_initial()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(3.))
        .px(px(8.))
        .py(px(3.))
        .rounded(px(6.))
        .bg(theme::raised())
        .text_size(px(theme::TINY))
        .text_color(colour)
}

fn at_left(block: gpui::Div) -> AnyElement {
    div()
        .w_full()
        .flex()
        .px(px(6.))
        .py(px(2.))
        .child(block)
        .into_any_element()
}

pub(super) fn notice(place: &str, text: String, colour: gpui::Rgba) -> AnyElement {
    at_left(notice_block(place, colour).child(div().min_w_0().child(select::label(text))))
}
