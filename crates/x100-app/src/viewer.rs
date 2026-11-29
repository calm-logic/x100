//! The full-screen evidence viewer: one overlay over the window that every place evidence shows
//! opens, from a task's thread, a file's thread and the media of a comment. It shows the item at
//! full size with a caption (what it is, its task and who made it); the arrow keys go through the
//! same list, which stops at either end; Esc, a click outside the panel and × close it. A GIF plays
//! on its own. GPUI has no video player and no GIF frame stepping, so a video or any other file
//! is shown by name, with Save, which writes it to a folder the builder picks and reveals it.
//!
//! The view holds no state of its own beyond a text file it has read: what is shown, and where the
//! arrow keys go, comes from the session.

use gpui::{
    Context, Entity, FocusHandle, FontWeight, KeyDownEvent, MouseButton, Subscription, Window, div,
    prelude::*, relative,
};
use x100_client::viewer::{Item, Kind};
use x100_core::id::FileId;

use crate::session::{Session, SessionEvent};
use crate::{files, platform, select, theme, widgets};

/// A text file read for the viewer.
enum Text {
    Loading,
    Ready(String),
    Failed(String),
}

pub struct FullScreen {
    session: Entity<Session>,
    focus: FocusHandle,
    /// The text file on show, once it has been read.
    text: Option<(FileId, Text)>,
    /// What Save said, when it was used.
    saved: Option<String>,
    _subscription: Subscription,
}

impl FullScreen {
    pub fn new(session: Entity<Session>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| {
            if matches!(event, SessionEvent::Viewer) {
                this.load(cx);
                cx.notify();
            }
        });
        let mut this = Self {
            session,
            focus: cx.focus_handle(),
            text: None,
            saved: None,
            _subscription: subscription,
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

    /// Reads the file on show, if it is text and was not read already.
    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.current(cx) else {
            self.text = None;
            return;
        };
        if item.kind != Kind::Text {
            self.text = None;
            return;
        }
        if self.text.as_ref().is_some_and(|(f, _)| *f == item.file) {
            return;
        }
        let file = item.file;
        let Some(project) = self.session.read(cx).selected() else {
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
        let Some(project) = self.session.read(cx).selected() else {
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
            let name = std::path::Path::new(&item.name)
                .file_name()
                .map(|n| n.to_owned())
                .unwrap_or_else(|| item.file.to_string().into());
            let result = async {
                let (_, bytes) = client
                    .read_file(project, item.file)
                    .await
                    .map_err(|e| e.to_string())?;
                let path = folder.join(name);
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

    fn text_body(&self, file: FileId) -> gpui::AnyElement {
        match &self.text {
            Some((f, Text::Ready(s))) if *f == file => div()
                .id("viewer-text")
                .debug_selector(|| "viewer-text".into())
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p(crate::theme::px(12.))
                .rounded(crate::theme::px(8.))
                .bg(theme::bg())
                .font_family(theme::MONO)
                .text_size(crate::theme::px(theme::SMALL))
                .text_color(theme::body())
                .child(select::text(s.clone()))
                .into_any_element(),
            Some((f, Text::Failed(why))) if *f == file => div()
                .text_size(crate::theme::px(theme::SMALL))
                .text_color(theme::error())
                .child(select::text(format!("Could not read it: {why}")))
                .into_any_element(),
            _ => div()
                .text_size(crate::theme::px(theme::SMALL))
                .text_color(theme::dim())
                .child("Reading it\u{2026}")
                .into_any_element(),
        }
    }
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
        let project = self.session.read(cx).selected();
        let height = window.viewport_size().height * 0.7;
        let body = match item.kind {
            Kind::Image | Kind::Gif => match project {
                Some(p) => {
                    files::recording(&self.session, p, item.file, &item.media_type, height, cx)
                }
                None => div().into_any_element(),
            },
            Kind::Text => self.text_body(item.file),
            Kind::Video | Kind::Other => div()
                .flex()
                .flex_col()
                .items_center()
                .gap(crate::theme::px(6.))
                .text_size(crate::theme::px(theme::SMALL))
                .text_color(theme::muted())
                .child(select::text(item.name.clone()))
                .child(
                    div()
                        .text_size(crate::theme::px(theme::TINY))
                        .text_color(theme::dim())
                        .child(select::text(format!(
                            "{} has no preview here. Save it to open it in its own app.",
                            item.media_type
                        ))),
                )
                .into_any_element(),
        };
        let caption = item.caption();
        let saved = self.saved.clone();

        div()
            .id("viewer")
            .debug_selector(|| "viewer".into())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(
                |this, e: &KeyDownEvent, _, cx| match e.keystroke.key.as_str() {
                    "escape" => this.close(cx),
                    "left" | "up" => this.step(-1, cx),
                    "right" | "down" => this.step(1, cx),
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
                    .gap(crate::theme::px(10.))
                    .p(crate::theme::px(14.))
                    .rounded(crate::theme::px(12.))
                    .bg(theme::raised())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(crate::theme::px(10.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(crate::theme::px(theme::TEXT))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::text())
                                    .child(select::text(caption)),
                            )
                            .child(
                                div()
                                    .debug_selector(|| "viewer-position".into())
                                    .flex_none()
                                    .text_size(crate::theme::px(theme::TINY))
                                    .text_color(theme::dim())
                                    .child(format!("{at} of {of}")),
                            )
                            .child(
                                widgets::clickable("viewer-close")
                                    .debug_selector(|| "viewer-close".into())
                                    .flex_none()
                                    .size(crate::theme::px(28.))
                                    .rounded(crate::theme::px(7.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(crate::theme::px(theme::TEXT))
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
                            .items_center()
                            .gap(crate::theme::px(8.))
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
                            .children(saved.map(|s| {
                                div()
                                    .min_w_0()
                                    .text_size(crate::theme::px(theme::TINY))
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
