use gpui::{
    App, Context, Entity, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ObjectFit, PinchEvent, Pixels, Point, ScrollEvent, Size, Window, div, img, point,
    prelude::*, size,
};

use crate::session::Session;
use crate::theme;
use crate::viewer::picture::Picture;
use crate::zoom::px;

const MARGIN: f32 = 0.92;
const KEEP: f32 = 64.;
const MAX_ZOOM: f32 = 16.;
const STEP: f32 = 1.25;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub viewport: Size<f32>,
    pub image: Size<f32>,
    pub zoom: f32,
    pub offset: Point<f32>,
}

impl Frame {
    pub fn fitted(viewport: Size<f32>, image: Size<f32>) -> Self {
        let mut f = Self {
            viewport,
            image,
            zoom: 1.,
            offset: point(0., 0.),
        };
        f.zoom = f.fit();
        f
    }

    pub fn fit(&self) -> f32 {
        let w = self.viewport.width * MARGIN / self.image.width.max(1.);
        let h = self.viewport.height * MARGIN / self.image.height.max(1.);
        w.min(h).min(1.)
    }

    pub fn min_zoom(&self) -> f32 {
        self.fit().min(1.) / 4.
    }

    pub fn is_fitted(&self) -> bool {
        (self.zoom - self.fit()).abs() < 1e-4 && self.offset == point(0., 0.)
    }

    pub fn shown(&self) -> (Point<f32>, Size<f32>) {
        let s = size(self.image.width * self.zoom, self.image.height * self.zoom);
        let origin = point(
            self.viewport.width / 2. + self.offset.x - s.width / 2.,
            self.viewport.height / 2. + self.offset.y - s.height / 2.,
        );
        (origin, s)
    }

    pub fn contains(&self, at: Point<f32>) -> bool {
        let (o, s) = self.shown();
        at.x >= o.x && at.x <= o.x + s.width && at.y >= o.y && at.y <= o.y + s.height
    }

    pub fn zoom_at(&mut self, at: Point<f32>, to: f32) {
        let to = to.clamp(self.min_zoom(), MAX_ZOOM.max(self.fit()));
        let center = point(self.viewport.width / 2., self.viewport.height / 2.);
        let on_image = point(
            (at.x - center.x - self.offset.x) / self.zoom,
            (at.y - center.y - self.offset.y) / self.zoom,
        );
        self.zoom = to;
        self.offset = point(
            at.x - center.x - on_image.x * to,
            at.y - center.y - on_image.y * to,
        );
        self.keep_in();
    }

    pub fn pan(&mut self, by: Point<f32>) {
        self.offset = point(self.offset.x + by.x, self.offset.y + by.y);
        self.keep_in();
    }

    pub fn toggle(&mut self, at: Point<f32>) {
        if self.is_fitted() && self.fit() < 1. {
            self.zoom_at(at, 1.);
        } else {
            *self = Self::fitted(self.viewport, self.image);
        }
    }

    fn keep_in(&mut self) {
        let (w, h) = (self.image.width * self.zoom, self.image.height * self.zoom);
        let reach = |view: f32, len: f32| (view / 2. + len / 2. - KEEP.min(len)).max(0.);
        let (rx, ry) = (
            reach(self.viewport.width, w),
            reach(self.viewport.height, h),
        );
        self.offset = point(self.offset.x.clamp(-rx, rx), self.offset.y.clamp(-ry, ry));
    }
}

pub struct Lightbox {
    pictures: Vec<Picture>,
    at: usize,
    frame: Option<Frame>,
    pointer: Point<f32>,
    drag: Option<(Point<f32>, bool)>,
    session: Entity<Session>,
    focus: FocusHandle,
}

pub fn open(
    session: &Entity<Session>,
    pictures: Vec<Picture>,
    at: usize,
    window: &mut Window,
    cx: &mut App,
) {
    if pictures.is_empty() {
        return;
    }
    let s = session.clone();
    let lightbox = cx.new(|cx| Lightbox {
        at: at.min(pictures.len() - 1),
        pictures,
        frame: None,
        pointer: point(0., 0.),
        drag: None,
        session: s,
        focus: cx.focus_handle(),
    });
    let focus = lightbox.read(cx).focus.clone();
    window.focus(&focus, cx);
    session.update(cx, |s, cx| s.set_lightbox(Some(lightbox), cx));
}

fn at(p: Point<Pixels>) -> Point<f32> {
    point(f32::from(p.x), f32::from(p.y))
}

impl Lightbox {
    pub fn showing(&self) -> usize {
        self.at
    }

    pub fn frame(&self) -> Option<Frame> {
        self.frame
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.session.update(cx, |s, cx| s.set_lightbox(None, cx));
    }

    pub fn go(&mut self, by: isize, cx: &mut Context<Self>) {
        let n = self.pictures.len() as isize;
        self.at = (self.at as isize + by).rem_euclid(n) as usize;
        self.frame = None;
        cx.notify();
    }

    pub fn zoom_at(&mut self, pointer: Point<f32>, factor: f32, cx: &mut Context<Self>) {
        if let Some(f) = &mut self.frame {
            f.zoom_at(pointer, f.zoom * factor);
            cx.notify();
        }
    }

    pub fn pan(&mut self, by: Point<f32>, cx: &mut Context<Self>) {
        if let Some(f) = &mut self.frame {
            f.pan(by);
            cx.notify();
        }
    }

    fn key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let pointer = if self.pointer == point(0., 0.) {
            self.frame.map_or(self.pointer, |f| {
                point(f.viewport.width / 2., f.viewport.height / 2.)
            })
        } else {
            self.pointer
        };
        match event.keystroke.key.as_str() {
            "escape" => self.close(cx),
            "right" => self.go(1, cx),
            "left" => self.go(-1, cx),
            "+" | "=" => self.zoom_at(pointer, STEP, cx),
            "-" => self.zoom_at(pointer, 1. / STEP, cx),
            "0" => {
                if let Some(f) = &mut self.frame {
                    f.toggle(pointer);
                    cx.notify();
                }
            }
            _ => {}
        }
        cx.stop_propagation();
    }

    fn down(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let p = at(event.position);
        self.pointer = p;
        if event.click_count == 2
            && let Some(f) = &mut self.frame
        {
            f.toggle(p);
            self.drag = None;
            return cx.notify();
        }
        self.drag = Some((p, false));
    }

    fn moved(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let p = at(event.position);
        let last = std::mem::replace(&mut self.pointer, p);
        if let Some((start, moved)) = &mut self.drag
            && event.pressed_button == Some(MouseButton::Left)
        {
            *moved |= (p.x - start.x).abs() + (p.y - start.y).abs() > 3.;
            self.pan(point(p.x - last.x, p.y - last.y), cx);
        }
    }

    fn up(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        let Some((_, moved)) = self.drag.take() else {
            return;
        };
        let on_image = self.frame.is_some_and(|f| f.contains(at(event.position)));
        if !moved && !on_image {
            self.close(cx);
        }
    }

    fn wheel(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let dy = f32::from(event.delta.pixel_delta(px(20.)).y);
        self.pointer = at(event.position);
        self.zoom_at(self.pointer, (dy / 300.).exp(), cx);
    }

    fn pinch(&mut self, event: &PinchEvent, cx: &mut Context<Self>) {
        self.pointer = at(event.position);
        self.zoom_at(self.pointer, 1. + event.delta, cx);
    }
}

impl Render for Lightbox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let viewport = size(f32::from(viewport.width), f32::from(viewport.height));
        let picture = &self.pictures[self.at];
        let image = size(picture.width as f32, picture.height as f32);
        let frame = match self.frame {
            Some(f) if f.viewport == viewport && f.image == image => f,
            Some(f) if f.image == image => Frame { viewport, ..f },
            _ => Frame::fitted(viewport, image),
        };
        self.frame = Some(frame);
        let (origin, shown) = frame.shown();
        let count = self.pictures.len();
        div()
            .id("lightbox")
            .debug_selector(|| "lightbox".into())
            .track_focus(&self.focus)
            .occlude()
            .absolute()
            .inset_0()
            .bg(gpui::rgba(0x000000e0))
            .on_key_down(cx.listener(|this, e, _, cx| this.key(e, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e, _, cx| this.down(e, cx)),
            )
            .on_mouse_move(cx.listener(|this, e, _, cx| this.moved(e, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, e, _, cx| this.up(e, cx)),
            )
            .on_scroll(cx.listener(|this, e, _, cx| this.wheel(e, cx)))
            .on_pinch(cx.listener(|this, e, _, cx| this.pinch(e, cx)))
            .child(
                div()
                    .debug_selector(|| "lightbox-image".into())
                    .absolute()
                    .left(px(origin.x))
                    .top(px(origin.y))
                    .w(px(shown.width))
                    .h(px(shown.height))
                    .child(
                        img(picture.image.clone())
                            .size_full()
                            .object_fit(ObjectFit::Fill),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .bottom(px(16.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .debug_selector(|| "lightbox-caption".into())
                            .px(px(12.))
                            .py(px(5.))
                            .rounded(px(8.))
                            .bg(gpui::rgba(0x1c1c1ee6))
                            .text_size(px(theme::SMALL))
                            .text_color(theme::text())
                            .child(format!(
                                "{}{} · {}%",
                                picture.name,
                                if count > 1 {
                                    format!(" · {} of {count}", self.at + 1)
                                } else {
                                    String::new()
                                },
                                (frame.zoom * 100.).round()
                            )),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame() -> Frame {
        Frame::fitted(size(1000., 800.), size(2000., 1000.))
    }

    #[test]
    fn an_image_opens_fitted_and_zooms_around_the_pointer() {
        let mut f = frame();
        assert!((f.zoom - 0.46).abs() < 1e-4, "{}", f.zoom);
        assert!(f.is_fitted());
        let pointer = point(700., 300.);
        let before = (pointer.x - 500. - f.offset.x) / f.zoom;
        f.zoom_at(pointer, 1.);
        let after = (pointer.x - 500. - f.offset.x) / f.zoom;
        assert!(
            (before - after).abs() < 1e-3,
            "the point under the pointer stays"
        );
        assert_eq!(f.zoom, 1.);
        f.zoom_at(pointer, 1000.);
        assert_eq!(f.zoom, MAX_ZOOM);
        f.zoom_at(pointer, 0.);
        assert!((f.zoom - f.fit() / 4.).abs() < 1e-5);
    }

    #[test]
    fn panning_never_takes_the_image_out_of_the_window() {
        let mut f = frame();
        f.zoom_at(point(500., 400.), 1.);
        f.pan(point(-100000., 100000.));
        let (o, s) = f.shown();
        assert!(
            o.x + s.width >= KEEP - 1e-3 && o.y <= 800. - KEEP + 1e-3,
            "{o:?} {s:?}"
        );
        assert!(o.x + s.width <= KEEP + 1e-3, "it stops at the edge: {o:?}");
    }

    #[test]
    fn zero_toggles_between_fit_and_actual_size() {
        let mut f = frame();
        f.toggle(point(500., 400.));
        assert_eq!(f.zoom, 1.);
        f.toggle(point(500., 400.));
        assert!(f.is_fitted());
        let small = Frame::fitted(size(1000., 800.), size(100., 50.));
        assert_eq!(small.zoom, 1., "a small image is not blown up to fit");
    }
}
