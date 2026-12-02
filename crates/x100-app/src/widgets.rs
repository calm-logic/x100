//! The small pieces the mock repeats: the effort pips, a progress meter, a pill, a
//! segmented switch, buttons, disclosure headers and a hover tip.

use gpui::{
    BoxShadow, Context, Div, ElementId, Rgba, SharedString, Stateful, Window, div, point,
    prelude::*, px, relative,
};
use x100_core::effort::{Effort, EffortRange};

use crate::{select, theme};

/// The four effort levels: lit inside `range`, bright at `now`.
pub fn pips(range: EffortRange, now: Option<Effort>) -> Div {
    div().flex().gap(px(3.)).children(Effort::ALL.map(|e| {
        let colour = if Some(e) == now {
            theme::text()
        } else if range.contains(e) {
            theme::pip_in()
        } else {
            theme::pip_off()
        };
        div().w(px(14.)).h(px(3.)).rounded(px(2.)).bg(colour)
    }))
}

/// A thin progress bar, `done` out of 100.
pub fn meter(done: u8) -> Div {
    div()
        .w_full()
        .h(px(3.))
        .rounded(px(2.))
        .bg(theme::meter_track())
        .child(
            div()
                .h_full()
                .w(relative(f32::from(done.min(100)) / 100.))
                .rounded(px(2.))
                .bg(theme::text()),
        )
}

/// A borderless rounded label, such as the driver an agent is on.
pub fn pill(text: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .px(px(9.))
        .py(px(3.))
        .rounded_full()
        .bg(theme::raised())
        .text_size(px(theme::TINY))
        .text_color(theme::body())
        .whitespace_nowrap()
        .child(select::text(text.into()))
}

/// A small dot: live, unseen or idle.
pub fn dot(size: f32, colour: Rgba) -> Div {
    div().flex_none().size(px(size)).rounded_full().bg(colour)
}

pub use crate::glass::segments;

/// A borderless clickable control that rests slightly translucent and brightens to full white on
/// hover. Used for icon buttons, clickable labels, nav items and secondary actions; primary
/// actions use [`crate::glass::primary`] instead.
pub fn clickable(id: impl Into<ElementId>) -> Stateful<Div> {
    clickable_active(id, false)
}

/// Like [`clickable`], staying at full brightness while `active` (selected or open).
pub fn clickable_active(id: impl Into<ElementId>, active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .cursor_pointer()
        .text_color(theme::text())
        .opacity(if active {
            1.0
        } else {
            theme::INTERACTIVE_IDLE_OPACITY
        })
        .hover(|s| s.opacity(1.0))
}

/// An option in [`segments`]. The chosen one is bright, and sits on the toggle's glass.
pub fn segment(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
) -> Stateful<Div> {
    clickable_active(id, on)
        .px(px(10.))
        .py(px(4.))
        .rounded_full()
        .text_size(px(theme::SMALL))
        .whitespace_nowrap()
        .child(label.into())
}

/// A borderless secondary button. A primary action is [`crate::glass::primary`].
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    clickable(id)
        .flex_none()
        .px(px(10.))
        .py(px(5.))
        .rounded_full()
        .text_size(px(theme::SMALL))
        .child(label.into())
}

/// A borderless round icon button holding one symbol, such as "+".
pub fn round_button(id: impl Into<ElementId>, symbol: &'static str) -> Stateful<Div> {
    clickable(id)
        .flex_none()
        .size(px(28.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(16.))
        .line_height(px(16.))
        .child(symbol)
}

/// A section's header row: a chevron, the title and how many it holds. Clicking it is the
/// caller's to wire, to open or fold what is under it.
pub fn disclosure(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    count: usize,
    open: bool,
) -> Stateful<Div> {
    clickable_active(id, open)
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(6.))
        .py(px(4.))
        .rounded(px(6.))
        .text_size(px(theme::TINY))
        .child(
            div()
                .w(px(10.))
                .child(if open { "\u{25be}" } else { "\u{25b8}" }),
        )
        .child(
            div()
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(title.into().to_uppercase()),
        )
        .child(div().text_color(theme::body()).child(count.to_string()))
}

/// A short line of words shown while the pointer rests on an element.
pub struct HoverTip(pub SharedString);

impl Render for HoverTip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(9.))
            .py(px(5.))
            .rounded(px(7.))
            .bg(theme::raised())
            .shadow(vec![BoxShadow {
                color: gpui::hsla(0., 0., 0., 0.55),
                offset: point(px(0.), px(4.)),
                blur_radius: px(14.),
                spread_radius: px(0.),
                inset: false,
            }])
            .text_size(px(theme::TINY))
            .text_color(theme::body())
            .child(self.0.clone())
    }
}
