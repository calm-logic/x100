mod fill;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::zoom::px;
use gpui::{
    AnyElement, App, Bounds, BoxShadow, ClickEvent, Corners, ElementId, Hsla, MouseButton, Pixels,
    Point, RenderImage, SharedString, Window, canvas, div, hsla, point, prelude::*, quad, size,
};

use crate::{theme, widgets};
use fill::{Fill, Ring};

fn white(a: f32) -> Hsla {
    hsla(0., 0., 1., a)
}

const HOVER: f32 = 0.5;
const PRESS: f32 = 0.6;
const RING_EVERY: f32 = 0.18;
const FLOW: f32 = 11.;
const FLOW_FPS: f32 = 12.;
const PAD: (f32, f32) = (15., 6.);

#[derive(Clone, Copy)]
struct Shadows {
    rim: f32,
    top: f32,
    top_y: f32,
    pool: Option<(f32, f32)>,
    inner: (f32, f32),
    outer: Option<(f32, f32)>,
}

impl Shadows {
    fn lerp(self, to: Self, t: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        let pair = |a: (f32, f32), b: (f32, f32)| (mix(a.0, b.0), mix(a.1, b.1));
        Self {
            rim: mix(self.rim, to.rim),
            top: mix(self.top, to.top),
            top_y: mix(self.top_y, to.top_y),
            pool: self.pool.zip(to.pool).map(|(a, b)| pair(a, b)),
            inner: pair(self.inner, to.inner),
            outer: self.outer.zip(to.outer).map(|(a, b)| pair(a, b)),
        }
    }
}

#[derive(Clone, Copy)]
struct Kind {
    shadows: [Shadows; 2],
    lifts: bool,
    glows: bool,
}

const PRIMARY: Kind = Kind {
    shadows: [
        Shadows {
            rim: 0.6,
            top: 0.95,
            top_y: 1.5,
            pool: Some((0.1, 20.)),
            inner: (0.14, 24.),
            outer: Some((0.16, 28.)),
        },
        Shadows {
            rim: 0.85,
            top: 1.,
            top_y: 1.5,
            pool: Some((0.16, 22.)),
            inner: (0.22, 30.),
            outer: Some((0.3, 44.)),
        },
    ],
    lifts: true,
    glows: true,
};

const RIM_ONLY: Shadows = Shadows {
    rim: 0.6,
    top: 0.95,
    top_y: 1.,
    pool: None,
    inner: (0.14, 14.),
    outer: None,
};

const TOGGLE: Kind = {
    let rest = Shadows {
        rim: 0.6,
        top: 0.95,
        top_y: 1.,
        pool: None,
        inner: (0.16, 14.),
        outer: Some((0.14, 14.)),
    };
    Kind {
        shadows: [rest, rest],
        lifts: false,
        glows: false,
    }
};

pub fn bezier(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    let curve = |a: f32, b: f32, s: f32| {
        let u = 1. - s;
        3. * u * u * s * a + 3. * u * s * s * b + s * s * s
    };
    let (mut lo, mut hi) = (0f32, 1f32);
    for _ in 0..24 {
        let mid = (lo + hi) / 2.;
        if curve(x1, x2, mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    curve(y1, y2, (lo + hi) / 2.)
}

fn ease(t: f32) -> f32 {
    bezier(0.25, 0.1, 0.25, 1., t)
}

fn spring(t: f32) -> f32 {
    bezier(0.2, 1.5, 0.4, 1., t)
}

fn squash(t: f32) -> (f32, f32) {
    const KEYS: [(f32, f32, f32); 5] = [
        (0., 1., 1.),
        (0.22, 1.05, 0.86),
        (0.48, 0.96, 1.07),
        (0.72, 1.02, 0.98),
        (1., 1., 1.),
    ];
    let t = t.clamp(0., 1.);
    for w in KEYS.windows(2) {
        let (a, b) = (w[0], w[1]);
        if t <= b.0 {
            let k = bezier(0.2, 1.4, 0.4, 1., (t - a.0) / (b.0 - a.0));
            return (a.1 + (b.1 - a.1) * k, a.2 + (b.2 - a.2) * k);
        }
    }
    (1., 1.)
}

fn shadow(color: Hsla, x: f32, y: f32, css_blur: f32, inset: bool) -> BoxShadow {
    BoxShadow {
        color,
        offset: point(px(x), px(y)),
        blur_radius: px(css_blur / 2.),
        spread_radius: px(0.),
        inset,
    }
}

enum Motion {
    Frames,
    Drift,
    Still,
}

#[derive(Default)]
struct Glass {
    hovered: bool,
    hover_changed: Option<(Instant, f32)>,
    bounds: Bounds<Pixels>,
    pointer: Point<Pixels>,
    rings: Vec<(Instant, Point<Pixels>, bool)>,
    last_ring: Option<Instant>,
    press: Option<Instant>,
    turned: f32,
    turning_since: Option<Instant>,
    drawn: Option<(Fill, Arc<RenderImage>)>,
    drift_pending: Rc<Cell<bool>>,
}

impl Glass {
    fn progress(&self, now: Instant) -> f32 {
        let Some((at, from)) = self.hover_changed else {
            return if self.hovered { 1. } else { 0. };
        };
        let step = (now - at).as_secs_f32() / HOVER;
        if self.hovered {
            (from + step).min(1.)
        } else {
            (from - step).max(0.)
        }
    }

    fn hover_by(&self, now: Instant, curve: fn(f32) -> f32) -> f32 {
        let p = self.progress(now);
        if self.hovered {
            curve(p)
        } else {
            1. - curve(1. - p)
        }
    }

    fn lift(&self, now: Instant) -> f32 {
        self.hover_by(now, spring)
    }

    fn hover(&mut self, hovered: bool, still: bool, now: Instant) {
        if hovered == self.hovered {
            return;
        }
        self.hover_changed = Some((now, self.progress(now)));
        self.hovered = hovered;
        if let Some(at) = self.turning_since.take() {
            self.turned += (now - at).as_secs_f32();
        }
        if hovered && !still {
            self.turning_since = Some(now);
        }
    }

    fn moved(&mut self, at: Point<Pixels>, still: bool, now: Instant) {
        self.pointer = at - self.bounds.origin;
        let due = self
            .last_ring
            .is_none_or(|t| (now - t).as_secs_f32() > RING_EVERY);
        if due && !still {
            self.last_ring = Some(now);
            self.rings.push((now, self.pointer, false));
        }
    }

    fn pressed(&mut self, at: Point<Pixels>, still: bool, now: Instant) {
        self.pointer = at - self.bounds.origin;
        if !still {
            self.rings.push((now, self.pointer, true));
            self.press = Some(now);
        }
    }

    fn paint(
        &mut self,
        window: &mut Window,
        bounds: Bounds<Pixels>,
        kind: Kind,
        label: bool,
        now: Instant,
    ) -> Motion {
        let since = |at: Instant| (now - at).as_secs_f32();
        self.bounds = bounds;
        self.rings
            .retain(|(at, _, big)| since(*at) < Ring::lasts(*big));
        self.press = self.press.filter(|at| since(*at) < PRESS);
        let shade = self.hover_by(now, ease);
        let lift = if kind.lifts { self.lift(now) } else { 0. };
        let (sx, sy) = self.press.map_or((1., 1.), |at| squash(since(at) / PRESS));
        let grow = 1. + 0.02 * lift;
        let (w, h) = (
            bounds.size.width * sx * grow,
            bounds.size.height * sy * grow,
        );
        let centre = bounds.center() - point(px(0.), gpui::px(lift));
        let rect = Bounds::new(centre - point(w / 2., h / 2.), size(w, h));
        let corners = Corners::all(w.min(h) / 2.);
        let s = kind.shadows[0].lerp(kind.shadows[1], shade);

        if let Some((a, blur)) = s.outer {
            window.paint_drop_shadows(rect, corners, &[shadow(white(a), 0., 0., blur, false)]);
        }
        let (fw, fh) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        let fill = Fill {
            width: fw,
            height: fh,
            scale: window.scale_factor(),
            glow: if kind.glows { shade } else { 0. },
            pointer: (f32::from(self.pointer.x), f32::from(self.pointer.y)),
            turn: (self.turned + self.turning_since.map_or(0., since)) / FLOW
                * std::f32::consts::TAU,
            rings: self
                .rings
                .iter()
                .map(|(at, c, big)| Ring {
                    x: f32::from(c.x),
                    y: f32::from(c.y),
                    age: since(*at),
                    big: *big,
                })
                .collect(),
            label: label.then_some([PAD.0, PAD.1, fw - 2. * PAD.0, fh - 2. * PAD.1]),
        };
        let image = self.image(window, fill);
        if let Err(e) = window.paint_image(rect, rect, corners, image, 0, false) {
            log::warn!("could not paint the glass: {e}");
        }
        let mut inset = vec![
            shadow(white(s.top), 0., s.top_y, 0., true),
            shadow(white(s.inner.0), 0., 0., s.inner.1, true),
        ];
        if let Some((a, blur)) = s.pool {
            inset.push(shadow(white(a), 0., -12., blur, true));
        }
        window.paint_inset_shadows(rect, corners, &inset);
        window.paint_quad(quad(
            rect,
            corners,
            theme::transparent(),
            px(1.),
            white(s.rim),
            Default::default(),
        ));

        let hovering = self.hover_changed.is_some_and(|(at, _)| since(at) < HOVER);
        if hovering || self.press.is_some() || !self.rings.is_empty() {
            Motion::Frames
        } else if self.turning_since.is_some() {
            Motion::Drift
        } else {
            Motion::Still
        }
    }

    fn image(&mut self, window: &mut Window, fill: Fill) -> Arc<RenderImage> {
        if let Some((drawn, image)) = &self.drawn
            && *drawn == fill
        {
            return Arc::clone(image);
        }
        let (w, h) = fill.pixels();
        let pixels = image::RgbaImage::from_raw(w, h, fill.paint())
            .expect("the fill paints four bytes for every pixel");
        let image = Arc::new(RenderImage::new([image::Frame::new(pixels)]));
        if let Some((_, old)) = self.drawn.replace((fill, Arc::clone(&image)))
            && let Err(e) = window.drop_image(old)
        {
            log::warn!("could not release the glass's last frame: {e}");
        }
        image
    }
}

fn schedule(window: &mut Window, cx: &mut App, motion: Motion, pending: &Rc<Cell<bool>>) {
    match motion {
        Motion::Frames => window.request_animation_frame(),
        Motion::Drift if window.is_window_active() && !pending.get() => {
            pending.set(true);
            let pending = Rc::clone(pending);
            let view = window.current_view();
            window
                .spawn(cx, async move |cx| {
                    let after = Duration::from_secs_f32(1. / FLOW_FPS);
                    cx.background_executor().timer(after).await;
                    pending.set(false);
                    cx.update(move |_, cx| cx.notify(view)).ok();
                })
                .detach();
        }
        Motion::Drift | Motion::Still => {}
    }
}

type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct Primary {
    id: ElementId,
    label: Option<SharedString>,
    icon: Option<AnyElement>,
    outer_glow: bool,
    selector: Option<String>,
    tip: Option<SharedString>,
    on_click: Option<OnClick>,
}

pub fn primary(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Primary {
    Primary {
        id: id.into(),
        label: Some(label.into()),
        icon: None,
        outer_glow: true,
        selector: None,
        tip: None,
        on_click: None,
    }
}

pub fn primary_icon(id: impl Into<ElementId>, icon: impl IntoElement) -> Primary {
    Primary {
        id: id.into(),
        label: None,
        icon: Some(icon.into_any_element()),
        outer_glow: true,
        selector: None,
        tip: None,
        on_click: None,
    }
}

impl Primary {
    pub fn rim_only(mut self) -> Self {
        self.outer_glow = false;
        self
    }

    pub fn selector(mut self, selector: impl Into<String>) -> Self {
        self.selector = Some(selector.into());
        self
    }

    pub fn tip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tip = Some(tip.into());
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }
}

impl RenderOnce for Primary {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id.clone(), cx, |_, _| Glass::default());
        let kind = if self.outer_glow {
            PRIMARY
        } else {
            Kind {
                shadows: [RIM_ONLY, RIM_ONLY],
                ..PRIMARY
            }
        };
        let lift = state.read(cx).lift(Instant::now());
        let glass = {
            let state = state.clone();
            canvas(
                |_, _, _| (),
                move |bounds, (), window, cx| {
                    let pending = Rc::clone(&state.read(cx).drift_pending);
                    let motion = state.update(cx, |g, _| {
                        g.paint(window, bounds, kind, true, Instant::now())
                    });
                    schedule(window, cx, motion, &pending);
                },
            )
            .absolute()
            .inset_0()
        };
        let (hover_state, move_state, press_state) = (state.clone(), state.clone(), state);
        let on_click = self.on_click;
        let selector = self.selector;
        let is_icon = self.icon.is_some();
        let named = self.label.clone().or_else(|| self.tip.clone());
        let content = div()
            .relative()
            .top(px(-lift))
            .when_some(selector.clone(), |d, s| {
                d.debug_selector(move || format!("primary-{s}"))
            })
            .when_some(self.label, |d, text| d.whitespace_nowrap().child(text))
            .when_some(self.icon, |d, icon| {
                d.flex().items_center().justify_center().child(icon)
            });
        div()
            .id(self.id)
            .when_some(selector, |d, s| d.debug_selector(move || s.clone()))
            .relative()
            .flex_none()
            .when(is_icon, |d| {
                d.size(px(28.)).flex().items_center().justify_center()
            })
            .when(!is_icon, |d| d.px(px(PAD.0)).py(px(PAD.1)))
            .rounded_full()
            .cursor_pointer()
            .text_size(px(theme::SMALL))
            .line_height(px(14.))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(theme::text())
            .child(glass)
            .child(content)
            .on_hover(move |hovered, window, cx| {
                hover_state.update(cx, |g, cx| {
                    g.hover(*hovered, cx.reduce_motion(), Instant::now());
                    cx.notify();
                });
                window.refresh();
            })
            .on_mouse_move(move |e, _, cx| {
                move_state.update(cx, |g, cx| {
                    g.moved(e.position, cx.reduce_motion(), Instant::now());
                    cx.notify();
                });
            })
            .on_mouse_down(MouseButton::Left, move |e, window, cx| {
                press_state.update(cx, |g, cx| {
                    g.pressed(e.position, cx.reduce_motion(), Instant::now());
                });
                window.refresh();
            })
            .when_some(self.tip, widgets::tipped)
            .role(gpui::Role::Button)
            .when_some(named, |d, name| d.aria_label(name))
            .when_some(on_click, |d, f| d.on_click(move |e, w, cx| f(e, w, cx)))
    }
}

#[derive(Default)]
struct Glide {
    on: Option<usize>,
    from: Option<Bounds<Pixels>>,
    to: Option<Bounds<Pixels>>,
    since: Option<Instant>,
    glass: Glass,
}

fn glide(from: Bounds<Pixels>, to: Bounds<Pixels>, t: f32) -> Bounds<Pixels> {
    let (lead, trail) = (0.32, 0.56);
    let ease = |d: f32| bezier(0.3, 1.25, 0.45, 1., t / d);
    let edge =
        |a: Pixels, b: Pixels, leads: bool| a + (b - a) * ease(if leads { lead } else { trail });
    let right = to.left() > from.left();
    let down = to.top() > from.top();
    let left = edge(from.left(), to.left(), !right);
    let rgt = edge(from.right(), to.right(), right);
    let top = edge(from.top(), to.top(), !down);
    let bottom = edge(from.bottom(), to.bottom(), down);
    Bounds::from_corners(point(left, top), point(rgt, bottom))
}

#[derive(IntoElement)]
pub struct Segments {
    id: ElementId,
    on: Option<usize>,
    items: Vec<AnyElement>,
}

pub fn segments(
    id: impl Into<ElementId>,
    on: Option<usize>,
    items: impl IntoIterator<Item = AnyElement>,
) -> Segments {
    Segments {
        id: id.into(),
        on,
        items: items.into_iter().collect(),
    }
}

impl RenderOnce for Segments {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id.clone(), cx, |_, _| Glide::default());
        let spots: Rc<RefCell<Vec<Option<Bounds<Pixels>>>>> =
            Rc::new(RefCell::new(vec![None; self.items.len()]));
        let on = self.on;
        let read = Rc::clone(&spots);
        let paint_state = state.clone();
        let glass = canvas(
            |_, _, _| (),
            move |_, (), window, cx| {
                let Some(target) = on.and_then(|i| read.borrow().get(i).copied().flatten()) else {
                    return;
                };
                let now = Instant::now();
                let still = cx.reduce_motion();
                let pending = Rc::clone(&paint_state.read(cx).glass.drift_pending);
                let motion = paint_state.update(cx, |g, _| {
                    let moved = g.on.is_some() && g.on != on;
                    let shown = match (g.from, g.to, g.since) {
                        (Some(f), Some(t), Some(at)) => glide(f, t, (now - at).as_secs_f32()),
                        _ => target,
                    };
                    if moved && !still {
                        g.from = Some(shown);
                        g.since = Some(now);
                    } else if g.to != Some(target) && !moved {
                        g.from = Some(target);
                        g.since = None;
                    }
                    g.on = on;
                    g.to = Some(target);
                    g.since = g.since.filter(|at| (now - *at).as_secs_f32() < 0.6);
                    let rect = match (g.from, g.since) {
                        (Some(f), Some(at)) => glide(f, target, (now - at).as_secs_f32()),
                        _ => target,
                    };
                    let motion = g.glass.paint(window, rect, TOGGLE, false, now);
                    if g.since.is_some() {
                        Motion::Frames
                    } else {
                        motion
                    }
                });
                schedule(window, cx, motion, &pending);
            },
        )
        .absolute()
        .inset_0();
        let items = self.items.into_iter().enumerate().map(|(i, item)| {
            let write = Rc::clone(&spots);
            div()
                .relative()
                .child(
                    canvas(
                        move |b, _, _| {
                            if let Some(slot) = write.borrow_mut().get_mut(i) {
                                *slot = Some(b);
                            }
                        },
                        |_, (), _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
                .child(item)
        });
        let (move_state, leave_state, press_state) = (state.clone(), state.clone(), state);
        div()
            .id(self.id)
            .relative()
            .flex()
            .p(px(3.))
            .gap(px(2.))
            .rounded_full()
            .bg(theme::raised())
            .child(glass)
            .children(items)
            .on_mouse_move(move |e, _, cx| {
                move_state.update(cx, |g, cx| {
                    let (still, now) = (cx.reduce_motion(), Instant::now());
                    let on = g.glass.bounds.contains(&e.position);
                    g.glass.hover(on, still, now);
                    if on {
                        g.glass.moved(e.position, still, now);
                    }
                    cx.notify();
                });
            })
            .on_hover(move |hovered, _, cx| {
                if !*hovered {
                    leave_state.update(cx, |g, cx| {
                        g.glass.hover(false, cx.reduce_motion(), Instant::now());
                        cx.notify();
                    });
                }
            })
            .on_mouse_down(MouseButton::Left, move |e, window, cx| {
                press_state.update(cx, |g, cx| {
                    if g.glass.bounds.contains(&e.position) {
                        g.glass
                            .pressed(e.position, cx.reduce_motion(), Instant::now());
                    }
                });
                window.refresh();
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_easings_start_and_end_where_they_should() {
        for (x1, y1, x2, y2) in [(0.3, 1.25, 0.45, 1.), (0.2, 1.4, 0.4, 1.)] {
            assert!(bezier(x1, y1, x2, y2, 0.).abs() < 1e-3);
            assert!((bezier(x1, y1, x2, y2, 1.) - 1.).abs() < 1e-3);
        }
        assert_eq!(squash(1.), (1., 1.));
        let (sx, sy) = squash(0.12);
        assert!(
            sx > 1. && sy < 1.,
            "wide and short early in a press: {sx} {sy}"
        );
    }

    #[test]
    fn moving_leaves_rings_no_closer_than_the_mock_does() {
        let mut g = Glass::default();
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        for ms in [0, 50, 100, 150, 200, 250, 400] {
            g.moved(point(px(10.), px(10.)), false, at(ms));
        }
        assert_eq!(g.rings.len(), 3, "rings at 0, 200 and 400 ms");
        g.moved(point(px(10.), px(10.)), true, at(1000));
        assert_eq!(g.rings.len(), 3, "no rings under reduced motion");
    }

    #[test]
    fn a_press_squeezes_and_sends_a_big_ring_unless_motion_is_reduced() {
        let mut g = Glass::default();
        let now = Instant::now();
        g.pressed(point(px(5.), px(5.)), true, now);
        assert!(g.press.is_none() && g.rings.is_empty());
        g.pressed(point(px(5.), px(5.)), false, now);
        assert!(g.press.is_some());
        assert!(g.rings.iter().any(|(_, _, big)| *big));
    }

    #[test]
    fn the_light_turns_only_while_hovered() {
        let mut g = Glass::default();
        let t0 = Instant::now();
        g.hover(true, false, t0);
        g.hover(false, false, t0 + Duration::from_secs(2));
        assert!((g.turned - 2.).abs() < 1e-3);
        assert!(g.turning_since.is_none());
        g.hover(true, true, t0 + Duration::from_secs(3));
        assert!(g.turning_since.is_none(), "still under reduced motion");
    }
}
