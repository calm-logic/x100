use gpui::{
    AnyElement, App, BoxShadow, Context, CursorStyle, Entity, FocusHandle, FontWeight,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, PinchEvent,
    Pixels, Point, ScrollEvent, Size, Stateful, Task, Window, div, hsla, img, point, prelude::*,
    size,
};
use x100_client::file_links;
use x100_client::found_files::Moved;
use x100_core::repo_file::{self, FileKind};
use x100_proto::ReadPath;

use crate::chat::icons;
use crate::found::FileTarget;
use crate::session::{Session, SessionEvent};
use crate::viewer::picture::{self, Picture, Resolution};
use crate::viewer::reveal::{self, Way};
use crate::viewer::video::VideoPlayer;
use crate::viewer::{Loaded, pdf};
use crate::zoom::px;
use crate::{theme, widgets, words};

const MARGIN: f32 = 0.86;
const KEEP: f32 = 64.;
const MAX_ZOOM: f32 = 16.;
const STEP: f32 = 1.25;

const ICON_PREV: &str = r#"<path d="m15 18-6-6 6-6"/>"#;
const ICON_NEXT: &str = r#"<path d="m9 18 6-6-6-6"/>"#;
const ICON_ZOOM_OUT: &str = r#"<circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5M8 11h6"/>"#;
const ICON_ZOOM_IN: &str =
    r#"<circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5M11 8v6M8 11h6"/>"#;
const ICON_FIT: &str = r#"<path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5"/>"#;
const ICON_ACTUAL: &str = r#"<path d="M9 4v5H4M15 4v5h5M9 20v-5H4M15 20v-5h5"/>"#;
const ICON_IMAGE: &str = r#"<rect x="3" y="4" width="18" height="16" rx="2"/><circle cx="8.5" cy="9.5" r="1.5"/><path d="m21 15-5-5L5 20"/>"#;
const ICON_PDF: &str = r#"<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><path d="M14 2v6h6M8 13h8M8 17h5"/>"#;
const ICON_VIDEO: &str = r#"<rect x="2" y="4" width="20" height="16" rx="2"/><path d="M7 4v16M17 4v16M2 9h5M2 15h5M17 9h5M17 15h5"/>"#;
const ICON_PLAY: &str = r#"<polygon points="7 4 20 12 7 20 7 4"/>"#;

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum PicturesKind {
    Image,
    Pdf,
}

enum Media {
    Loading {
        name: String,
    },
    Pictures {
        items: Vec<Picture>,
        at: usize,
        kind: PicturesKind,
        absolute: Option<String>,
    },
    Video {
        name: String,
        media_type: String,
        size: u64,
        absolute: Option<String>,
        player: Option<Entity<VideoPlayer>>,
    },
    Error {
        name: String,
        message: String,
        absolute: Option<String>,
    },
}

enum Full {
    Idle,
    Retrying,
    Loading,
    Ready(Picture, Option<std::sync::Arc<gpui::RenderImage>>),
    Failed(String),
}

pub struct Lightbox {
    media: Media,
    full: Full,
    frame: Option<Frame>,
    pointer: Point<f32>,
    drag: Option<(Point<f32>, bool)>,
    session: Entity<Session>,
    focus: FocusHandle,
    _load: Option<Task<()>>,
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
    let lightbox = cx.new(|cx| {
        let mut lb = Lightbox {
            media: Media::Pictures {
                at: at.min(pictures.len() - 1),
                items: pictures,
                kind: PicturesKind::Image,
                absolute: None,
            },
            full: Full::Idle,
            frame: None,
            pointer: point(0., 0.),
            drag: None,
            session: s,
            focus: cx.focus_handle(),
            _load: None,
        };
        cx.on_release(|lb: &mut Lightbox, cx| lb.release_full(cx))
            .detach();
        cx.subscribe(&lb.session, |lb, _, event, cx| {
            if matches!(event, SessionEvent::FilesMoved(Moved::Anywhere))
                && matches!(lb.full, Full::Failed(_))
            {
                lb.load_current(cx);
                cx.notify();
            }
        })
        .detach();
        lb.load_current(cx);
        lb
    });
    let focus = lightbox.read(cx).focus.clone();
    window.focus(&focus, cx);
    session.update(cx, |s, cx| s.set_lightbox(Some(lightbox), cx));
}

pub fn open_target(session: &Entity<Session>, target: FileTarget, cx: &mut App) {
    let name = target.display_name(session, cx);
    let s = session.clone();
    let lightbox = cx.new(|cx| {
        let mut lb = Lightbox {
            media: Media::Loading { name },
            full: Full::Idle,
            frame: None,
            pointer: point(0., 0.),
            drag: None,
            session: s,
            focus: cx.focus_handle(),
            _load: None,
        };
        lb.load_target(target, cx);
        lb
    });
    session.update(cx, |s, cx| s.set_lightbox(Some(lightbox), cx));
}

pub fn open_loaded(session: &Entity<Session>, loaded: Loaded, cx: &mut App) {
    let s = session.clone();
    let name = loaded.path.clone();
    let lightbox = cx.new(|cx| {
        let mut lb = Lightbox {
            media: Media::Loading { name },
            full: Full::Idle,
            frame: None,
            pointer: point(0., 0.),
            drag: None,
            session: s,
            focus: cx.focus_handle(),
            _load: None,
        };
        lb.decode_loaded(loaded, cx);
        lb
    });
    session.update(cx, |s, cx| s.set_lightbox(Some(lightbox), cx));
}

fn at(p: Point<Pixels>) -> Point<f32> {
    point(f32::from(p.x), f32::from(p.y))
}

fn glass_shadow() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: hsla(0., 0., 0., 0.45),
        offset: point(px(0.), px(6.)),
        blur_radius: px(20.),
        spread_radius: px(0.),
        inset: false,
    }]
}

fn stop_mouse<E: gpui::InteractiveElement>(el: E) -> E {
    el.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

fn icon_base(
    id: impl Into<gpui::ElementId>,
    selector: &'static str,
    tip: &'static str,
    size_px: f32,
) -> Stateful<gpui::Div> {
    stop_mouse(widgets::tipped(
        div()
            .id(id)
            .debug_selector(move || selector.into())
            .flex_none()
            .size(px(size_px))
            .rounded_full()
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .text_color(theme::text()),
        tip.into(),
    ))
}

fn control_button(
    id: impl Into<gpui::ElementId>,
    selector: &'static str,
    tip: &'static str,
    size_px: f32,
) -> Stateful<gpui::Div> {
    icon_base(id, selector, tip, size_px).hover(|s| s.bg(gpui::rgba(0xffffff1a)))
}

fn floating_circle(
    id: impl Into<gpui::ElementId>,
    selector: &'static str,
    tip: &'static str,
    size_px: f32,
) -> Stateful<gpui::Div> {
    icon_base(id, selector, tip, size_px)
        .bg(gpui::rgba(0x18181be8))
        .border_1()
        .border_color(gpui::rgba(0xffffff1c))
        .shadow(glass_shadow())
        .hover(|s| {
            s.bg(gpui::rgba(0x27272bf2))
                .border_color(gpui::rgba(0xffffff33))
        })
}

impl Lightbox {
    pub fn focus(&self) -> FocusHandle {
        self.focus.clone()
    }

    pub fn showing(&self) -> usize {
        match &self.media {
            Media::Pictures { at, .. } => *at,
            _ => 0,
        }
    }

    pub fn count(&self) -> usize {
        match &self.media {
            Media::Pictures { items, .. } => items.len(),
            _ => 0,
        }
    }

    pub fn is_pdf(&self) -> bool {
        matches!(
            &self.media,
            Media::Pictures {
                kind: PicturesKind::Pdf,
                ..
            }
        )
    }

    pub fn is_video(&self) -> bool {
        matches!(&self.media, Media::Video { .. })
    }

    pub fn is_loading(&self) -> bool {
        matches!(&self.media, Media::Loading { .. })
            || matches!(self.full, Full::Loading | Full::Retrying)
    }

    pub fn error(&self) -> Option<&str> {
        match (&self.media, &self.full) {
            (Media::Error { message, .. }, _) | (_, Full::Failed(message)) => Some(message),
            _ => None,
        }
    }

    pub fn frame(&self) -> Option<Frame> {
        self.frame
    }

    fn load_target(&mut self, target: FileTarget, cx: &mut Context<Self>) {
        let client = self.session.read(cx).client().clone();
        self._load = Some(cx.spawn(async move |this, cx| {
            let fetched = match &target {
                FileTarget::Repo { project, found, .. } => client
                    .request(ReadPath {
                        project: *project,
                        path: found.path.clone(),
                        from: found.from,
                        offset: 0,
                    })
                    .await
                    .map(|c| Loaded {
                        path: c.path,
                        absolute: Some(c.absolute),
                        origin: String::new(),
                        read_from: Some(c.read_from),
                        size: c.size,
                        kind: c.kind,
                        media_type: c.media_type,
                        data: c.data.0,
                        next: None,
                    })
                    .map_err(|e| (found.path.clone(), file_links::refusal(&e))),
                FileTarget::Upload { project, file } => client
                    .read_file(*project, *file)
                    .await
                    .map(|(file, data)| {
                        let sniffed = repo_file::sniff(&file.name, &data);
                        Loaded {
                            path: file.name,
                            absolute: None,
                            origin: String::new(),
                            read_from: None,
                            size: file.size,
                            kind: sniffed.kind,
                            media_type: sniffed.media_type.into(),
                            data,
                            next: None,
                        }
                    })
                    .map_err(|e| ("file".into(), file_links::refusal(&e))),
            };
            let _ = this.update(cx, |lb, cx| match fetched {
                Ok(loaded) => lb.decode_loaded(loaded, cx),
                Err((name, message)) => {
                    lb.media = Media::Error {
                        name,
                        message,
                        absolute: None,
                    };
                    cx.notify();
                }
            });
        }));
    }

    fn decode_loaded(&mut self, loaded: Loaded, cx: &mut Context<Self>) {
        if loaded.data.is_empty() {
            self.media = Media::Error {
                name: loaded.path,
                message: "This file is larger than x100 previews. Open it with the system's app."
                    .into(),
                absolute: loaded.absolute,
            };
            cx.notify();
            return;
        }
        match loaded.kind {
            FileKind::Video => {
                let player = VideoPlayer::open(loaded.media_type.clone(), loaded.data, cx);
                if let Some(player) = &player {
                    cx.observe(player, |_, _, cx| cx.notify()).detach();
                }
                self.media = Media::Video {
                    name: loaded.path,
                    media_type: loaded.media_type,
                    size: loaded.size,
                    absolute: loaded.absolute,
                    player,
                };
                self.frame = None;
                cx.notify();
            }
            FileKind::Pdf => {
                let (name, absolute, data) = (loaded.path, loaded.absolute, loaded.data);
                self._load = Some(cx.spawn(async move |this, cx| {
                    let rendered = {
                        let name = name.clone();
                        cx.background_executor()
                            .spawn(async move { pdf::pages(&name, data) })
                            .await
                    };
                    let _ = this.update(cx, |lb, cx| {
                        lb.media = match rendered {
                            Ok(items) if !items.is_empty() => Media::Pictures {
                                items,
                                at: 0,
                                kind: PicturesKind::Pdf,
                                absolute,
                            },
                            Ok(_) => Media::Error {
                                name,
                                message: "This PDF has no pages.".into(),
                                absolute,
                            },
                            Err(message) => Media::Error {
                                name,
                                message,
                                absolute,
                            },
                        };
                        lb.frame = None;
                        cx.notify();
                    });
                }));
            }
            FileKind::Image => {
                let (name, media_type, absolute, data) =
                    (loaded.path, loaded.media_type, loaded.absolute, loaded.data);
                self._load = Some(cx.spawn(async move |this, cx| {
                    let decoded = {
                        let name = name.clone();
                        cx.background_executor()
                            .spawn(async move { picture::decode(&name, &media_type, &data) })
                            .await
                    };
                    let _ = this.update(cx, |lb, cx| {
                        lb.media = match decoded {
                            Ok(pic) => Media::Pictures {
                                items: vec![pic],
                                at: 0,
                                kind: PicturesKind::Image,
                                absolute,
                            },
                            Err(message) => Media::Error {
                                name,
                                message,
                                absolute,
                            },
                        };
                        lb.frame = None;
                        cx.notify();
                    });
                }));
            }
            _ => {
                self.media = Media::Error {
                    name: loaded.path,
                    message: "This file cannot be previewed in the media viewer.".into(),
                    absolute: loaded.absolute,
                };
                cx.notify();
            }
        }
    }

    fn release_full(&mut self, cx: &mut App) {
        self._load = None;
        if let Full::Ready(full, animation) = std::mem::replace(&mut self.full, Full::Idle) {
            cx.defer(move |cx| {
                if let Some(image) = animation {
                    cx.drop_image(image, None);
                }
                if let Some(gif) = full.animated {
                    gif.remove_asset(cx);
                }
                cx.drop_image(full.image, None);
            });
        }
    }

    fn load_current(&mut self, cx: &mut Context<Self>) {
        self.release_full(cx);
        let Media::Pictures { items, at, .. } = &self.media else {
            return;
        };
        let Some((target, version)) = items[*at].source.clone() else {
            return;
        };
        self.full = Full::Loading;
        let client = self.session.read(cx).client().clone();
        self._load = Some(cx.spawn(async move |this, cx| {
            let loaded = picture::load(
                client,
                target,
                Resolution::Full(version),
                cx.background_executor().clone(),
            )
            .await;
            let _ = this.update(cx, |lb, cx| {
                lb.full = match loaded {
                    Ok(picture) => Full::Ready(picture, None),
                    Err(message) => Full::Failed(message),
                };
                cx.notify();
            });
        }));
    }

    fn retry(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.full, Full::Failed(_)) {
            return;
        }
        let Media::Pictures { items, at, .. } = &self.media else {
            return;
        };
        let Some((target, _)) = items[*at].source.clone() else {
            return;
        };
        self.full = if self
            .session
            .update(cx, |s, cx| s.retry_thumbnail(&target, cx))
        {
            Full::Retrying
        } else {
            Full::Failed("Too many previews are loading. Try again shortly.".into())
        };
        cx.notify();
    }

    pub(crate) fn retry_failed(
        &mut self,
        target: &FileTarget,
        error: String,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.full, Full::Retrying)
            && let Media::Pictures { items, at, .. } = &self.media
            && items[*at]
                .source
                .as_ref()
                .is_some_and(|(file, _)| file == target)
        {
            self.full = Full::Failed(error);
            cx.notify();
        }
    }

    pub(crate) fn refresh(&mut self, thumbnail: Picture, cx: &mut Context<Self>) {
        let Media::Pictures { items, at, .. } = &mut self.media else {
            return;
        };
        let Some((target, _)) = &thumbnail.source else {
            return;
        };
        let Some(index) = items
            .iter()
            .position(|p| p.source.as_ref().is_some_and(|(file, _)| file == target))
        else {
            return;
        };
        let changed = items[index].source != thumbnail.source;
        items[index] = thumbnail;
        if *at == index && (changed || matches!(self.full, Full::Failed(_) | Full::Retrying)) {
            self.load_current(cx);
            cx.notify();
        }
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.release_full(cx);
        self.session.update(cx, |s, cx| s.set_lightbox(None, cx));
    }

    pub fn go(&mut self, by: isize, cx: &mut Context<Self>) {
        let Media::Pictures { items, at, .. } = &mut self.media else {
            return;
        };
        if items.len() <= 1 {
            return;
        }
        let n = items.len() as isize;
        *at = (*at as isize + by).rem_euclid(n) as usize;
        self.load_current(cx);
        self.frame = None;
        cx.notify();
    }

    fn center_point(&self) -> Point<f32> {
        self.frame.map_or(self.pointer, |f| {
            point(f.viewport.width / 2., f.viewport.height / 2.)
        })
    }

    pub fn zoom_at(&mut self, pointer: Point<f32>, factor: f32, cx: &mut Context<Self>) {
        if let Some(f) = &mut self.frame {
            f.zoom_at(pointer, f.zoom * factor);
            cx.notify();
        }
    }

    pub fn zoom_center(&mut self, factor: f32, cx: &mut Context<Self>) {
        let center = self.center_point();
        self.zoom_at(center, factor, cx);
    }

    pub fn toggle_center(&mut self, cx: &mut Context<Self>) {
        let center = self.center_point();
        if let Some(f) = &mut self.frame {
            f.toggle(center);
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
            self.center_point()
        } else {
            self.pointer
        };
        match event.keystroke.key.as_str() {
            "escape" => self.close(cx),
            "right" | "pagedown" => self.go(1, cx),
            "left" | "pageup" => self.go(-1, cx),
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

    fn header_bar(
        &self,
        icon: &'static str,
        title: String,
        meta: Option<String>,
        absolute: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let reveal_path = absolute.clone();
        let open_path = absolute;
        div()
            .absolute()
            .top(px(16.))
            .left(px(20.))
            .right(px(20.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(stop_mouse(
                div()
                    .id("lightbox-caption")
                    .debug_selector(|| "lightbox-caption".into())
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .max_w(px(640.))
                    .px(px(14.))
                    .py(px(7.))
                    .rounded_full()
                    .bg(gpui::rgba(0x18181be8))
                    .border_1()
                    .border_color(gpui::rgba(0xffffff1a))
                    .shadow(glass_shadow())
                    .child(icons::drawn(icon, 14.))
                    .child(
                        div()
                            .text_size(px(theme::SMALL))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text())
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(title),
                    )
                    .when_some(meta, |d, meta| {
                        d.child(
                            div()
                                .flex_none()
                                .text_size(px(theme::TINY))
                                .text_color(theme::muted())
                                .whitespace_nowrap()
                                .child(meta),
                        )
                    }),
            ))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when_some(reveal_path, |d, path| {
                        d.child(
                            floating_circle(
                                "lightbox-reveal",
                                "lightbox-reveal",
                                "Show in folder",
                                34.,
                            )
                            .child(icons::drawn(icons::FOLDER, 15.))
                            .on_click(move |_, _, cx| {
                                reveal::daemon_file(path.clone(), Way::ShowInFolder, cx)
                            }),
                        )
                    })
                    .when_some(open_path, |d, path| {
                        d.child(
                            floating_circle(
                                "lightbox-open",
                                "lightbox-open",
                                "Open with system app",
                                34.,
                            )
                            .child(icons::drawn(icons::OPEN, 15.))
                            .on_click(move |_, _, cx| {
                                reveal::daemon_file(path.clone(), Way::OpenWithSystem, cx)
                            }),
                        )
                    })
                    .child(
                        floating_circle("lightbox-close", "lightbox-close", "Close (Esc)", 34.)
                            .child(icons::drawn(icons::CLOSE, 16.))
                            .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
                    ),
            )
            .into_any_element()
    }

    fn nav_arrows(&self, count: usize, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if count <= 1 {
            return Vec::new();
        }
        vec![
            div()
                .absolute()
                .left(px(20.))
                .top_0()
                .bottom_0()
                .flex()
                .items_center()
                .child(
                    floating_circle("lightbox-prev", "lightbox-prev", "Previous", 40.)
                        .child(icons::drawn(ICON_PREV, 18.))
                        .on_click(cx.listener(|this, _, _, cx| this.go(-1, cx))),
                )
                .into_any_element(),
            div()
                .absolute()
                .right(px(20.))
                .top_0()
                .bottom_0()
                .flex()
                .items_center()
                .child(
                    floating_circle("lightbox-next", "lightbox-next", "Next", 40.)
                        .child(icons::drawn(ICON_NEXT, 18.))
                        .on_click(cx.listener(|this, _, _, cx| this.go(1, cx))),
                )
                .into_any_element(),
        ]
    }

    fn zoom_toolbar(
        &self,
        frame: Frame,
        kind: PicturesKind,
        at: usize,
        count: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pct = format!("{}%", (frame.zoom * 100.).round());
        let fitted = frame.is_fitted();
        let fit_icon = if fitted { ICON_ACTUAL } else { ICON_FIT };
        let fit_tip = if fitted {
            "Actual size (0)"
        } else {
            "Fit to window (0)"
        };
        let divider = || {
            div()
                .flex_none()
                .w(px(1.))
                .h(px(16.))
                .mx(px(3.))
                .bg(gpui::rgba(0xffffff1a))
        };
        div()
            .absolute()
            .bottom(px(20.))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(stop_mouse(
                div()
                    .id("lightbox-toolbar")
                    .debug_selector(|| "lightbox-toolbar".into())
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .px(px(8.))
                    .py(px(5.))
                    .rounded_full()
                    .bg(gpui::rgba(0x18181bf0))
                    .border_1()
                    .border_color(gpui::rgba(0xffffff1c))
                    .shadow(glass_shadow())
                    .child(
                        control_button(
                            "lightbox-zoom-out",
                            "lightbox-zoom-out",
                            "Zoom out (-)",
                            30.,
                        )
                        .child(icons::drawn(ICON_ZOOM_OUT, 15.))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.zoom_center(1. / STEP, cx);
                        })),
                    )
                    .child(stop_mouse(
                        div()
                            .id("lightbox-zoom-pct")
                            .debug_selector(|| "lightbox-zoom-pct".into())
                            .min_w(px(48.))
                            .h(px(28.))
                            .px(px(6.))
                            .rounded_full()
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(theme::TINY))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text())
                            .hover(|s| s.bg(gpui::rgba(0xffffff14)))
                            .child(pct)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_center(cx))),
                    ))
                    .child(
                        control_button("lightbox-zoom-in", "lightbox-zoom-in", "Zoom in (+)", 30.)
                            .child(icons::drawn(ICON_ZOOM_IN, 15.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.zoom_center(STEP, cx);
                            })),
                    )
                    .child(divider())
                    .child(
                        control_button("lightbox-fit", "lightbox-fit", fit_tip, 30.)
                            .child(icons::drawn(fit_icon, 15.))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_center(cx))),
                    )
                    .when(count > 1, |d| {
                        let label = match kind {
                            PicturesKind::Pdf => format!("Page {} / {count}", at + 1),
                            PicturesKind::Image => format!("{} / {count}", at + 1),
                        };
                        d.child(divider()).child(
                            div()
                                .debug_selector(|| "lightbox-counter".into())
                                .px(px(8.))
                                .text_size(px(theme::TINY))
                                .text_color(theme::muted())
                                .whitespace_nowrap()
                                .child(label),
                        )
                    }),
            ))
            .into_any_element()
    }

    fn video_card(openable: bool) -> AnyElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(stop_mouse(
                div()
                    .id("lightbox-video-fallback")
                    .debug_selector(|| "lightbox-video-fallback".into())
                    .w(px(380.))
                    .max_w_full()
                    .p(px(28.))
                    .rounded(px(16.))
                    .bg(gpui::rgba(0x18181bf2))
                    .border_1()
                    .border_color(gpui::rgba(0xffffff1c))
                    .shadow(glass_shadow())
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .size(px(56.))
                            .rounded_full()
                            .bg(gpui::rgba(0xffffff12))
                            .border_1()
                            .border_color(gpui::rgba(0xffffff1f))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icons::drawn(ICON_PLAY, 24.)),
                    )
                    .child(
                        div()
                            .text_size(px(theme::SMALL))
                            .text_color(theme::muted())
                            .text_center()
                            .child(if openable {
                                "This window cannot play video here. Open it or show it in its \
                                 folder with the buttons above."
                            } else {
                                "This window cannot play video here."
                            }),
                    ),
            ))
            .into_any_element()
    }
}

impl Render for Lightbox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let viewport = size(f32::from(viewport.width), f32::from(viewport.height));
        let dragging = self.drag.is_some_and(|(_, moved)| moved);
        let base = div()
            .id("lightbox")
            .debug_selector(|| "lightbox".into())
            .track_focus(&self.focus)
            .occlude()
            .absolute()
            .inset_0()
            .bg(gpui::rgba(0x09090bee))
            .on_key_down(cx.listener(|this, e, _, cx| this.key(e, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e, _, cx| this.down(e, cx)),
            )
            .on_mouse_move(cx.listener(|this, e, _, cx| this.moved(e, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, e, _, cx| this.up(e, cx)),
            );

        match &self.media {
            Media::Loading { name } => {
                self.frame = None;
                let name = name.clone();
                base.child(
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .debug_selector(|| "lightbox-loading".into())
                                .px(px(16.))
                                .py(px(10.))
                                .rounded_full()
                                .bg(gpui::rgba(0x18181be8))
                                .border_1()
                                .border_color(gpui::rgba(0xffffff1a))
                                .text_size(px(theme::SMALL))
                                .text_color(theme::muted())
                                .child(format!("Loading {name}\u{2026}")),
                        ),
                )
                .child(self.header_bar(ICON_IMAGE, name, None, None, cx))
                .into_any_element()
            }
            Media::Error {
                name,
                message,
                absolute,
            } => {
                self.frame = None;
                let (name, message, absolute) = (name.clone(), message.clone(), absolute.clone());
                base.child(
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(stop_mouse(
                            div()
                                .id("lightbox-error")
                                .debug_selector(|| "lightbox-error".into())
                                .max_w(px(460.))
                                .p(px(24.))
                                .rounded(px(14.))
                                .bg(gpui::rgba(0x18181bf2))
                                .border_1()
                                .border_color(gpui::rgba(0xffffff1a))
                                .shadow(glass_shadow())
                                .text_size(px(theme::SMALL))
                                .text_color(theme::error())
                                .child(message),
                        )),
                )
                .child(self.header_bar(ICON_IMAGE, name, None, absolute, cx))
                .into_any_element()
            }
            Media::Video {
                name,
                media_type,
                size: size_bytes,
                absolute,
                player,
            } => {
                self.frame = None;
                let (name, media_type, size_bytes, absolute) = (
                    name.clone(),
                    media_type.clone(),
                    *size_bytes,
                    absolute.clone(),
                );
                let meta = Some(format!("{media_type} \u{b7} {}", words::size(size_bytes)));
                let body = match player {
                    Some(player) if player.read(cx).is_embedded(cx) => div()
                        .absolute()
                        .top(px(68.))
                        .bottom(px(24.))
                        .left(px(24.))
                        .right(px(24.))
                        .rounded(px(10.))
                        .overflow_hidden()
                        .border_1()
                        .border_color(gpui::rgba(0xffffff14))
                        .shadow(glass_shadow())
                        .child(player.clone())
                        .into_any_element(),
                    _ => Self::video_card(absolute.is_some()),
                };
                base.child(body)
                    .child(self.header_bar(ICON_VIDEO, name, meta, absolute, cx))
                    .into_any_element()
            }
            Media::Pictures {
                items,
                at,
                kind,
                absolute,
            } => {
                let count = items.len();
                let at = *at;
                let kind = *kind;
                let absolute = absolute.clone();
                if let Full::Ready(full, animation) = &mut self.full
                    && animation.is_none()
                    && let Some(gif) = &full.animated
                {
                    *animation = gif.clone().use_render_image(window, cx);
                }
                let (picture, animated) = match &self.full {
                    Full::Ready(full, animation) => {
                        (full, animation.clone().map(gpui::ImageSource::from))
                    }
                    _ => (
                        &items[at],
                        items[at].animated.clone().map(gpui::ImageSource::from),
                    ),
                };
                let image = size(picture.width as f32, picture.height as f32);
                let frame = match self.frame {
                    Some(f) if f.viewport == viewport && f.image == image => f,
                    Some(f) if f.image == image => Frame { viewport, ..f },
                    _ => Frame::fitted(viewport, image),
                };
                self.frame = Some(frame);
                let (origin, shown) = frame.shown();
                let icon = match kind {
                    PicturesKind::Pdf => ICON_PDF,
                    PicturesKind::Image => ICON_IMAGE,
                };
                let meta = Some(match (kind, count > 1) {
                    _ if matches!(self.full, Full::Retrying) => "Reloading preview…".into(),
                    _ if matches!(self.full, Full::Loading) => "Loading full image…".into(),
                    _ if matches!(self.full, Full::Failed(_)) => "Thumbnail only".into(),
                    (PicturesKind::Pdf, true) => format!("Page {} of {count}", at + 1),
                    (PicturesKind::Pdf, false) => "1 page".into(),
                    (PicturesKind::Image, true) => {
                        format!(
                            "{} \u{d7} {} \u{b7} {} of {count}",
                            picture.width,
                            picture.height,
                            at + 1
                        )
                    }
                    (PicturesKind::Image, false) => {
                        format!("{} \u{d7} {}", picture.width, picture.height)
                    }
                });
                let media_el = match animated {
                    Some(gif) => div()
                        .size_full()
                        .relative()
                        .child(
                            img(picture.image.clone())
                                .absolute()
                                .inset_0()
                                .size_full()
                                .object_fit(ObjectFit::Fill),
                        )
                        .child(
                            img(gif)
                                .id(("lightbox-gif", at))
                                .absolute()
                                .inset_0()
                                .size_full()
                                .object_fit(ObjectFit::Fill),
                        )
                        .into_any_element(),
                    None => img(picture.image.clone())
                        .size_full()
                        .object_fit(ObjectFit::Fill)
                        .into_any_element(),
                };
                let fitted = frame.is_fitted();
                base.on_scroll(cx.listener(|this, e, _, cx| this.wheel(e, cx)))
                    .on_pinch(cx.listener(|this, e, _, cx| this.pinch(e, cx)))
                    .cursor(if dragging {
                        CursorStyle::ClosedHand
                    } else {
                        CursorStyle::OpenHand
                    })
                    .child(
                        div()
                            .debug_selector(|| "lightbox-image".into())
                            .absolute()
                            .left(px(origin.x))
                            .top(px(origin.y))
                            .w(px(shown.width))
                            .h(px(shown.height))
                            .when(fitted, |d| {
                                d.rounded(px(6.))
                                    .overflow_hidden()
                                    .border_1()
                                    .border_color(gpui::rgba(0xffffff14))
                                    .shadow(glass_shadow())
                            })
                            .child(media_el),
                    )
                    .child(self.header_bar(icon, picture.name.clone(), meta, absolute, cx))
                    .when_some(self.error(), |d, message| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(68.))
                                .left_0()
                                .right_0()
                                .flex()
                                .justify_center()
                                .child(stop_mouse(
                                    widgets::clickable("lightbox-retry")
                                        .debug_selector(|| "lightbox-retry".into())
                                        .rounded(px(8.))
                                        .px(px(12.))
                                        .py(px(8.))
                                        .bg(gpui::rgba(0x18181bf2))
                                        .text_size(px(theme::SMALL))
                                        .text_color(theme::text())
                                        .child(format!("{message}  Retry"))
                                        .on_click(cx.listener(|lb, _, _, cx| {
                                            lb.retry(cx);
                                        })),
                                )),
                        )
                    })
                    .children(self.nav_arrows(count, cx))
                    .child(self.zoom_toolbar(frame, kind, at, count, cx))
                    .into_any_element()
            }
        }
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
        assert!((f.zoom - 0.43).abs() < 1e-4, "{}", f.zoom);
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
