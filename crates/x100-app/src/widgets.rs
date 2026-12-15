use std::time::Duration;

use crate::zoom::px;
use gpui::{
    Bounds, BoxShadow, Context, DispatchPhase, Div, ElementId, Entity, MouseButton, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Rgba, Role, SharedString, Stateful, Window, canvas, div, point,
    prelude::*, relative,
};
use x100_core::effort::{Effort, EffortRange};

use crate::{select, theme};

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

pub fn dot(size: f32, colour: Rgba) -> Div {
    div().flex_none().size(px(size)).rounded_full().bg(colour)
}

pub use crate::glass::segments;

pub fn clickable(id: impl Into<ElementId>) -> Stateful<Div> {
    clickable_active(id, false)
}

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

pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    clickable(id)
        .flex_none()
        .px(px(10.))
        .py(px(5.))
        .rounded_full()
        .text_size(px(theme::SMALL))
        .child(label.into())
}

pub fn icon_button(
    id: impl Into<ElementId>,
    tip: impl Into<SharedString>,
    on: bool,
) -> Stateful<Div> {
    let tip: SharedString = tip.into();
    clickable_active(id, on)
        .role(Role::Button)
        .aria_label(tip.clone())
        .flex_none()
        .size(px(24.))
        .rounded(px(7.))
        .flex()
        .items_center()
        .justify_center()
        .when(on, |d| d.bg(theme::selected()))
        .tooltip_show_delay(Duration::from_millis(160))
        .tooltip(move |_, cx| cx.new(|_| HoverTip(tip.clone())).into())
}

pub fn reachable(control: Stateful<Div>) -> Stateful<Div> {
    control.tab_index(0).focus_visible(|s| {
        s.opacity(1.).shadow(vec![BoxShadow {
            color: theme::text().into(),
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(1.5),
            inset: true,
        }])
    })
}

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

pub fn while_dragging<V: 'static>(
    view: &Entity<V>,
    is_dragged: fn(&V) -> bool,
    moved: fn(&mut V, Point<Pixels>, Bounds<Pixels>, &mut Context<V>),
    ended: fn(&mut V, &mut Context<V>),
) -> impl IntoElement {
    let view = view.clone();
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let dragged = view.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase != DispatchPhase::Bubble || !is_dragged(dragged.read(cx)) {
                    return;
                }
                dragged.update(cx, |v, cx| match event.pressed_button {
                    Some(MouseButton::Left) => moved(v, event.position, bounds, cx),
                    _ => ended(v, cx),
                });
            });
            let dragged = view.clone();
            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble
                    && event.button == MouseButton::Left
                    && is_dragged(dragged.read(cx))
                {
                    dragged.update(cx, ended);
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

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
            .debug_selector({
                let text = self.0.clone();
                move || format!("hover-tip: {text}")
            })
            .child(self.0.clone())
    }
}
