use std::cell::Cell;

use gpui::{
    CursorStyle, DispatchPhase, FollowMode, HitboxBehavior, ListOffset, ListState, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, ScrollDelta,
    ScrollEvent, canvas, fill, point, prelude::*,
};

use crate::{theme, zoom::px};

#[derive(Clone, Copy)]
struct Pan {
    origin: Point<Pixels>,
    last: Point<Pixels>,
    moved: bool,
}

pub fn middle_drag() -> impl IntoElement {
    canvas(
        |_, window, cx| window.use_state(cx, |_, _| Cell::new(None::<Pan>)),
        |_, pan, window, _| {
            let down = pan.clone();
            window.on_mouse_event(move |e: &MouseDownEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    down.read(cx)
                        .set((e.button == MouseButton::Middle).then_some(Pan {
                            origin: e.position,
                            last: e.position,
                            moved: false,
                        }));
                }
            });
            let moving = pan.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                let Some(mut drag) = moving.read(cx).get() else {
                    return;
                };
                if e.pressed_button != Some(MouseButton::Middle) {
                    moving.read(cx).set(None);
                    return;
                }
                let delta = e.position - drag.last;
                if !drag.moved && delta.x.abs().max(delta.y.abs()) < gpui::px(4.) {
                    return;
                }
                drag.last = e.position;
                drag.moved = true;
                moving.read(cx).set(Some(drag));
                let scroll = ScrollEvent {
                    position: drag.origin,
                    delta: ScrollDelta::Pixels(delta),
                    modifiers: e.modifiers,
                    ..Default::default()
                };
                window.defer(cx, move |window, cx| {
                    window.dispatch_event(PlatformInput::Scroll(scroll), cx);
                });
                cx.stop_propagation();
            });
            window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture
                    && e.button == MouseButton::Middle
                    && pan.read(cx).take().is_some_and(|drag| drag.moved)
                {
                    cx.stop_propagation();
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

#[derive(Clone, Copy)]
struct Track {
    top: Pixels,
    thumb: Pixels,
    travel: Pixels,
    max: Pixels,
}

impl Track {
    fn seek(self, list: &ListState, y: Pixels) {
        let fraction = (y - self.top) / self.travel;
        if fraction <= 0. {
            list.scroll_to(ListOffset {
                item_ix: 0,
                offset_in_item: Pixels::ZERO,
            });
        } else if fraction >= 1. {
            list.set_follow_mode(FollowMode::Tail);
        } else {
            list.set_offset_from_scrollbar(point(Pixels::ZERO, -self.max * fraction));
        }
    }
}

pub fn bar(list: ListState) -> impl IntoElement {
    let state = list.clone();
    canvas(
        move |bounds, window, cx| {
            let height = bounds.size.height;
            let max = state.max_offset_for_scrollbar().y;
            if max <= Pixels::ZERO || height <= Pixels::ZERO {
                return None;
            }
            let thumb = (height * (height / (height + max)))
                .max(px(26.))
                .min(height * 0.9);
            let travel = height - thumb;
            let offset = -state.scroll_px_offset_for_scrollbar().y;
            let track = Track {
                top: bounds.top(),
                thumb,
                travel,
                max,
            };
            let drag = window.use_state(cx, |_, _| Cell::new(None::<Pixels>));
            let hit = window.insert_hitbox(bounds, HitboxBehavior::BlockMouseExceptScroll);
            Some((track, travel * (offset / max).clamp(0., 1.), drag, hit))
        },
        move |bounds, layout, window, _| {
            let Some((track, offset, grip, hit)) = layout else {
                return;
            };
            let view = window.current_view();
            let mut rect = bounds;
            rect.origin.y += offset;
            rect.size.height = track.thumb;
            rect.origin.x += px(3.);
            rect.size.width -= px(6.);
            let active = hit.is_hovered(window) || list.is_scrollbar_dragging();
            let color = if active {
                theme::muted()
            } else {
                theme::dim().opacity(0.65)
            };
            window.paint_quad(fill(rect, color).corner_radii(px(3.)));
            window.set_cursor_style(CursorStyle::PointingHand, &hit);
            let pressed = list.clone();
            let down = grip.clone();
            window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture
                    || e.button != MouseButton::Left
                    || !hit.is_hovered(window)
                {
                    return;
                }
                let y = e.position.y;
                pressed.scrollbar_drag_started();
                let grab = if (rect.top()..=rect.bottom()).contains(&y) {
                    y - rect.top()
                } else {
                    let middle = track.thumb * 0.5;
                    track.seek(&pressed, y - middle);
                    middle
                };
                down.read(cx).set(Some(grab));
                window.prevent_default();
                cx.stop_propagation();
                cx.notify(view);
            });
            let moving = list.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase != DispatchPhase::Capture || !moving.is_scrollbar_dragging() {
                    return;
                }
                if let Some(grab) = grip.read(cx).get()
                    && e.pressed_button == Some(MouseButton::Left)
                {
                    track.seek(&moving, e.position.y - grab);
                } else {
                    moving.scrollbar_drag_ended();
                }
                cx.stop_propagation();
                cx.notify(view);
            });
            window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture
                    && e.button == MouseButton::Left
                    && list.is_scrollbar_dragging()
                {
                    list.scrollbar_drag_ended();
                    cx.stop_propagation();
                    cx.notify(view);
                }
            });
        },
    )
    .absolute()
    .right_0()
    .top(px(2.))
    .bottom(px(2.))
    .w(px(12.))
}
