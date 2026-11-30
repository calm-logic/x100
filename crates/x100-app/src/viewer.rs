//! The full-screen evidence viewer: one overlay over the window that every place evidence shows
//! opens, from a task's thread, a file's own thread and the media of a comment. It shows the item
//! at full size with a caption (what it is, its task and who made it); the arrow keys go through
//! the same list, which stops at either end; Esc, a click outside the panel and × close it.
//!
//! A GIF is decoded frame by frame, so Play, Pause and the frame steps work on it (Space and `,`
//! and `.` too). A video has no decoder in the app, so it is shown by name, with Save, and Open,
//! which hands the file to the system's own app. Text and logs show as scrollable monospace.
//!
//! The view holds no state of its own beyond what it has read or decoded: what is shown, and where
//! the arrow keys go, comes from the session.

use std::sync::Arc;
use std::time::Duration;

use gpui::{
    Context, Entity, FocusHandle, FontWeight, KeyDownEvent, MouseButton, ObjectFit, RenderImage,
    Subscription, Task, Window, div, img, prelude::*, px, relative,
};
use x100_client::viewer::{Item, Kind};
use x100_core::id::{FileId, ProjectId};

use crate::animation::{self, Reel};
use crate::session::{Session, SessionEvent};
use crate::{files, platform, select, theme, widgets};

/// A text file read for the viewer.
enum Text {
    Loading,
    Ready(String),
    Failed(String),
}

/// A GIF on show: decoded and ready to play, or not decoded.
enum Motion {
    Loading,
    Ready(Animation),
    /// Not decoded, for the reason given, so the GIF plays as GPUI plays it, with no controls.
    Native(String),
}

/// A GIF's frames as the viewer holds them: its bytes, how long each frame stays, and the one
/// frame on show. The reel decodes forward on the window's thread, one frame at a time.
struct Animation {
    bytes: Arc<Vec<u8>>,
    delays: Vec<Duration>,
    at: usize,
    shown: Arc<RenderImage>,
    reel: Option<Reel>,
    playing: bool,
}

impl Animation {
    /// Shows frame `target`. The reel moves on from where it is, or starts again from the file's
    /// beginning when it is past the frame.
    fn goto(&mut self, target: usize) -> Result<(), String> {
        let reel = self.reel.take();
        let (reel, shown) = animation::show(&self.bytes, reel, target)?;
        self.reel = Some(reel);
        self.shown = shown;
        self.at = target;
        Ok(())
    }
}

pub struct FullScreen {
    session: Entity<Session>,
    focus: FocusHandle,
    /// The text file on show, once it has been read.
    text: Option<(FileId, Text)>,
    /// The GIF on show, once it has been decoded.
    motion: Option<(FileId, Motion)>,
    /// The timer that moves a playing GIF on. Dropping it stops the GIF.
    ticker: Option<Task<()>>,
    /// Play was asked for while the GIF was still decoding: it starts once the frames are here.
    play_when_ready: bool,
    /// What Save or Open said, when it was used.
    saved: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl FullScreen {
    pub fn new(session: Entity<Session>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| {
            // A preview that has arrived may be the GIF or text on show, so it is looked at again.
            if matches!(event, SessionEvent::Viewer | SessionEvent::Preview) {
                this.load(cx);
                cx.notify();
            }
        });
        let mut this = Self {
            session,
            focus: cx.focus_handle(),
            text: None,
            motion: None,
            ticker: None,
            play_when_ready: false,
            saved: None,
            _subscriptions: vec![subscription],
        };
        this.load(cx);
        this
    }

    /// The handle the viewer takes the keyboard with, so the arrow keys and Esc reach it.
    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    fn current(&self, cx: &gpui::App) -> Option<Item> {
        self.session.read(cx).viewing().map(|v| v.current().clone())
    }

    fn project(&self, cx: &gpui::App) -> Option<ProjectId> {
        self.session.read(cx).selected()
    }

    /// Reads or decodes what is on show, if it is text or a GIF and not done already.
    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.current(cx) else {
            self.ticker = None;
            return;
        };
        if item.kind != Kind::Gif {
            self.ticker = None;
        }
        match item.kind {
            Kind::Text => self.load_text(&item, cx),
            Kind::Gif => self.load_gif(&item, cx),
            _ => {}
        }
    }

    /// Reads the file on show, if it is text and was not read already.
    fn load_text(&mut self, item: &Item, cx: &mut Context<Self>) {
        if self.text.as_ref().is_some_and(|(f, _)| *f == item.file) {
            return;
        }
        let file = item.file;
        let Some(project) = self.project(cx) else {
            return;
        };
        let client = self.session.read(cx).client().clone();
        self.text = Some((file, Text::Loading));
        cx.spawn(async move |this, cx| {
            let text = match client.read_file(project, file).await {
                Ok((_, bytes)) => Text::Ready(String::from_utf8_lossy(&bytes).into_owned()),
                Err(e) => Text::Failed(e.to_string()),
            };
            let _ = this.update(cx, |this, cx| {
                if this.text.as_ref().is_some_and(|(f, _)| *f == file) {
                    this.text = Some((file, text));
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads the GIF on show once its bytes are here, and decodes its frame timing and first
    /// frame in the background. Until then, and while that runs, it stays loading.
    fn load_gif(&mut self, item: &Item, cx: &mut Context<Self>) {
        let file = item.file;
        if self
            .motion
            .as_ref()
            .is_some_and(|(f, m)| *f == file && !matches!(m, Motion::Loading))
        {
            return;
        }
        self.ticker = None;
        self.play_when_ready = false;
        let Some(project) = self.project(cx) else {
            return;
        };
        let image = self
            .session
            .update(cx, |s, cx| s.image(project, file, &item.media_type, cx));
        let Some(image) = image else {
            let failed = self.session.read(cx).preview_failed(file);
            self.motion = Some((
                file,
                if failed {
                    Motion::Native("its bytes could not be read".into())
                } else {
                    Motion::Loading
                },
            ));
            return;
        };
        self.motion = Some((file, Motion::Loading));
        let bytes: Arc<Vec<u8>> = Arc::new(image.bytes.clone());
        let shared = bytes.clone();
        let task = cx.background_executor().spawn(async move {
            let delays = animation::delays(&shared)?;
            let (_, shown) = animation::show(&shared, None, 0)?;
            Ok::<_, String>((delays, shown))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.motion.as_ref().is_some_and(|(f, _)| *f == file) {
                    this.motion = Some((
                        file,
                        match result {
                            Ok((delays, shown)) => Motion::Ready(Animation {
                                bytes,
                                delays,
                                at: 0,
                                shown,
                                reel: None,
                                playing: false,
                            }),
                            Err(why) => Motion::Native(why),
                        },
                    ));
                    if std::mem::take(&mut this.play_when_ready) {
                        this.play(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn animation(&self) -> Option<&Animation> {
        match self.motion.as_ref() {
            Some((_, Motion::Ready(a))) => Some(a),
            _ => None,
        }
    }

    fn animation_mut(&mut self) -> Option<&mut Animation> {
        match self.motion.as_mut() {
            Some((_, Motion::Ready(a))) => Some(a),
            _ => None,
        }
    }

    /// The GIF on show, decoded: which frame is on show from 1, how many there are, and whether it
    /// is playing. `None` for anything else, or while it is still decoding.
    pub fn frame_state(&self) -> Option<(usize, usize, bool)> {
        self.animation()
            .map(|a| (a.at + 1, a.delays.len(), a.playing))
    }

    fn playing(&self) -> bool {
        self.animation().is_some_and(|a| a.playing)
    }

    /// Plays the GIF on show from where it is. A timer moves it on by each frame's delay.
    fn play(&mut self, cx: &mut Context<Self>) {
        if self
            .motion
            .as_ref()
            .is_some_and(|(_, m)| matches!(m, Motion::Loading))
        {
            // Asked for before the frames are here: it starts when they are.
            self.play_when_ready = true;
            cx.notify();
            return;
        }
        let Some(anim) = self.animation_mut() else {
            return;
        };
        if anim.playing {
            return;
        }
        anim.playing = true;
        self.ticker = Some(cx.spawn(async move |this, cx| {
            while let Some(delay) = this.update(cx, |this, _| this.frame_delay()).ok().flatten() {
                cx.background_executor().timer(delay).await;
                if this.update(cx, |this, cx| this.advance(cx)).is_err() {
                    break;
                }
            }
        }));
        cx.notify();
    }

    /// How long the frame on show stays, while the GIF plays.
    fn frame_delay(&self) -> Option<Duration> {
        self.animation()
            .filter(|a| a.playing)
            .map(|a| a.delays[a.at])
    }

    /// Moves a playing GIF to its next frame, back to the first after the last.
    fn advance(&mut self, cx: &mut Context<Self>) {
        let result = match self.animation_mut().filter(|a| a.playing) {
            Some(anim) => {
                let target = (anim.at + 1) % anim.delays.len();
                anim.goto(target)
            }
            None => return,
        };
        if let Err(why) = result {
            self.fail(why);
        }
        cx.notify();
    }

    /// The GIF cannot be decoded any further: it is shown as GPUI shows it, and stops.
    fn fail(&mut self, why: String) {
        self.ticker = None;
        if let Some((file, _)) = self.motion.take() {
            self.motion = Some((file, Motion::Native(why)));
        }
    }

    fn pause(&mut self, cx: &mut Context<Self>) {
        self.ticker = None;
        self.play_when_ready = false;
        if let Some(anim) = self.animation_mut() {
            anim.playing = false;
        }
        cx.notify();
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        if self.playing() || self.play_when_ready {
            self.pause(cx);
        } else {
            self.play(cx);
        }
    }

    /// Steps a GIF one frame back or forward. It pauses first, and stops at either end.
    fn frame(&mut self, by: isize, cx: &mut Context<Self>) {
        self.pause(cx);
        let result = match self.animation_mut() {
            Some(anim) => {
                let last = anim.delays.len() as isize - 1;
                let target = (anim.at as isize + by).clamp(0, last) as usize;
                if target == anim.at {
                    return;
                }
                anim.goto(target)
            }
            None => return,
        };
        if let Err(why) = result {
            self.fail(why);
        }
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.session.update(cx, |s, cx| s.close_viewer(cx));
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        self.session.update(cx, |s, cx| s.step_viewer(by, cx));
    }

    /// Writes the file on show into a folder the builder picks, then reveals it there.
    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.current(cx) else {
            return;
        };
        let Some(project) = self.project(cx) else {
            return;
        };
        let client = self.session.read(cx).client().clone();
        let picked = platform::choose_folder(cx, "Save the file to");
        cx.spawn(async move |this, cx| {
            let folder = match picked.await {
                Ok(Some(folder)) => folder,
                Ok(None) => return,
                Err(e) => {
                    let _ = this.update(cx, |this, cx| {
                        this.saved = Some(format!("Could not choose a folder: {e}"));
                        cx.notify();
                    });
                    return;
                }
            };
            let result = async {
                let (_, bytes) = client
                    .read_file(project, item.file)
                    .await
                    .map_err(|e| e.to_string())?;
                let path = folder.join(name_of(&item));
                std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
                Ok::<_, String>(path)
            }
            .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(path) => {
                        cx.reveal_path(&path);
                        this.saved = Some(format!("Saved to {}", path.display()));
                    }
                    Err(e) => this.saved = Some(format!("Could not save it: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Writes the file on show into a temporary folder and opens it with the system's own app,
    /// which is how a video plays here.
    fn open(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.current(cx) else {
            return;
        };
        let Some(project) = self.project(cx) else {
            return;
        };
        let client = self.session.read(cx).client().clone();
        cx.spawn(async move |this, cx| {
            let result = async {
                let (_, bytes) = client
                    .read_file(project, item.file)
                    .await
                    .map_err(|e| e.to_string())?;
                let dir = std::env::temp_dir().join("x100-viewer");
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                let path = dir.join(format!(
                    "{}-{}",
                    item.file,
                    name_of(&item).to_string_lossy()
                ));
                std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
                Ok::<_, String>(path)
            }
            .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(path) => {
                        cx.open_with_system(&path);
                        this.saved = Some(format!("Opened {}", path.display()));
                    }
                    Err(e) => this.saved = Some(format!("Could not open it: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn text_body(&self, file: FileId) -> gpui::AnyElement {
        match &self.text {
            Some((f, Text::Ready(s))) if *f == file => div()
                .id("viewer-text")
                .debug_selector(|| "viewer-text".into())
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p(px(12.))
                .rounded(px(8.))
                .bg(theme::bg())
                .font_family(theme::MONO)
                .text_size(px(theme::SMALL))
                .text_color(theme::body())
                .child(select::text(s.clone()))
                .into_any_element(),
            Some((f, Text::Failed(why))) if *f == file => div()
                .text_size(px(theme::SMALL))
                .text_color(theme::error())
                .child(select::text(format!("Could not read it: {why}")))
                .into_any_element(),
            _ => loading("Reading it\u{2026}"),
        }
    }

    /// A GIF decoded: its current frame at full size, drawn with no animation of its own.
    fn frame_body(&self, anim: &Animation, height: gpui::Pixels) -> gpui::AnyElement {
        div()
            .debug_selector(|| "viewer-frame-image".into())
            .w_full()
            .h(height)
            .child(
                img(anim.shown.clone())
                    .size_full()
                    .object_fit(ObjectFit::Contain),
            )
            .into_any_element()
    }

    fn gif_body(
        &self,
        item: &Item,
        height: gpui::Pixels,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        match &self.motion {
            Some((f, Motion::Ready(anim))) if *f == item.file => self.frame_body(anim, height),
            Some((f, Motion::Native(why))) if *f == item.file => {
                let Some(project) = self.project(cx) else {
                    return loading("Reading it\u{2026}");
                };
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.))
                    .child(files::recording(
                        &self.session,
                        project,
                        item.file,
                        &item.media_type,
                        height,
                        cx,
                    ))
                    .child(
                        div()
                            .debug_selector(|| "viewer-native".into())
                            .text_size(px(theme::TINY))
                            .text_color(theme::dim())
                            .child(select::text(format!(
                                "It plays on its own here: {why}, so it has no play or frame controls."
                            ))),
                    )
                    .into_any_element()
            }
            _ => loading("Reading it\u{2026}"),
        }
    }

    /// Play, Pause and the frame steps, with where the GIF is. Only for a decoded GIF.
    fn gif_controls(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let anim = self.animation()?;
        let (at, of) = (anim.at + 1, anim.delays.len());
        let playing = anim.playing;
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    widgets::button("viewer-play", if playing { "Pause" } else { "Play" })
                        .debug_selector(|| "viewer-play".into())
                        .on_click(cx.listener(|this, _, _, cx| this.toggle(cx))),
                )
                .child(
                    widgets::button("viewer-frame-back", "\u{25c0} Frame")
                        .debug_selector(|| "viewer-frame-back".into())
                        .on_click(cx.listener(|this, _, _, cx| this.frame(-1, cx))),
                )
                .child(
                    widgets::button("viewer-frame-next", "Frame \u{25b6}")
                        .debug_selector(|| "viewer-frame-next".into())
                        .on_click(cx.listener(|this, _, _, cx| this.frame(1, cx))),
                )
                .child(
                    div()
                        .debug_selector(|| "viewer-frame".into())
                        .text_size(px(theme::TINY))
                        .text_color(theme::dim())
                        .child(format!("Frame {at} of {of}")),
                )
                .into_any_element(),
        )
    }
}

/// A file's name as it is saved or opened: its own name, or its id where it has none.
fn name_of(item: &Item) -> std::ffi::OsString {
    std::path::Path::new(&item.name)
        .file_name()
        .map(|n| n.to_owned())
        .unwrap_or_else(|| item.file.to_string().into())
}

fn loading(text: &str) -> gpui::AnyElement {
    div()
        .text_size(px(theme::SMALL))
        .text_color(theme::dim())
        .child(text.to_owned())
        .into_any_element()
}

impl Render for FullScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(item) = self.current(cx) else {
            return div().into_any_element();
        };
        let (at, of) = self
            .session
            .read(cx)
            .viewing()
            .map(|v| v.position())
            .unwrap_or((1, 1));
        let height = window.viewport_size().height * 0.7;
        let body = match item.kind {
            Kind::Image => match self.project(cx) {
                Some(p) => {
                    files::recording(&self.session, p, item.file, &item.media_type, height, cx)
                }
                None => div().into_any_element(),
            },
            Kind::Gif => self.gif_body(&item, height, cx),
            Kind::Text => self.text_body(item.file),
            Kind::Video | Kind::Other => div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.))
                .text_size(px(theme::SMALL))
                .text_color(theme::muted())
                .child(select::text(item.name.clone()))
                .child(
                    div()
                        .text_size(px(theme::TINY))
                        .text_color(theme::dim())
                        .child(select::text(format!(
                            "{} has no preview here. Save it, or open it in its own app.",
                            item.media_type
                        ))),
                )
                .into_any_element(),
        };
        let caption = item.caption();
        let saved = self.saved.clone();
        let controls = self.gif_controls(cx);

        div()
            .id("viewer")
            .debug_selector(|| "viewer".into())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(
                |this, e: &KeyDownEvent, _, cx| match e.keystroke.key.as_str() {
                    "escape" => this.close(cx),
                    "left" | "up" => this.step(-1, cx),
                    "right" | "down" => this.step(1, cx),
                    "space" => this.toggle(cx),
                    "," => this.frame(-1, cx),
                    "." => this.frame(1, cx),
                    _ => {}
                },
            ))
            // A click on the dark backdrop closes; a click inside the panel does not reach it.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.close(cx)),
            )
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::rgba(0x000000d9))
            .child(
                div()
                    .debug_selector(|| "viewer-panel".into())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .w(relative(0.94))
                    .h(relative(0.92))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .p(px(14.))
                    .rounded(px(12.))
                    .bg(theme::raised())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(theme::TEXT))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::text())
                                    .child(select::text(caption)),
                            )
                            .child(
                                div()
                                    .debug_selector(|| "viewer-position".into())
                                    .flex_none()
                                    .text_size(px(theme::TINY))
                                    .text_color(theme::dim())
                                    .child(format!("{at} of {of}")),
                            )
                            .child(
                                widgets::clickable("viewer-close")
                                    .debug_selector(|| "viewer-close".into())
                                    .flex_none()
                                    .size(px(28.))
                                    .rounded(px(7.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(theme::TEXT))
                                    .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                                    .child("\u{00d7}"),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(body),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .children(controls)
                            .child(
                                widgets::button("viewer-previous", "Previous")
                                    .debug_selector(|| "viewer-previous".into())
                                    .on_click(cx.listener(|this, _, _, cx| this.step(-1, cx))),
                            )
                            .child(
                                widgets::button("viewer-next", "Next")
                                    .debug_selector(|| "viewer-next".into())
                                    .on_click(cx.listener(|this, _, _, cx| this.step(1, cx))),
                            )
                            .child(
                                widgets::button("viewer-save", "Save\u{2026}")
                                    .debug_selector(|| "viewer-save".into())
                                    .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                            )
                            .child(
                                widgets::button("viewer-open", "Open")
                                    .debug_selector(|| "viewer-open".into())
                                    .on_click(cx.listener(|this, _, _, cx| this.open(cx))),
                            )
                            .children(saved.map(|s| {
                                div()
                                    .min_w_0()
                                    .text_size(px(theme::TINY))
                                    .text_color(theme::muted())
                                    .child(select::text(s))
                            })),
                    ),
            )
            .into_any_element()
    }
}

/// The viewer's entity, made by the window when the session has something open.
pub type View = Entity<FullScreen>;
