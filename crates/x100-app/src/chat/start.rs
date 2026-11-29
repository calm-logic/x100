//! The start of a new project: the box for the first message, with no form. On the first run it
//! opens with [`super::opening`]. Sending creates the project. A small control under the box
//! opens the desktop's folder picker to start the project on an existing folder instead.

use std::time::Instant;

use gpui::{Context, Entity, MouseButton, Window, div, prelude::*};

use super::{Composer, Target, first_run, opening};
use crate::select;
use crate::session::Session;
use crate::theme;

pub struct StartView {
    composer: Entity<Composer>,
    choosing_folder: bool,
    folder_error: Option<String>,
    opening: Opening,
}

/// Whether the opening plays, and from when.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opening {
    /// Not on this start: a project exists, the OS asks for reduced motion, or it has played.
    Off,
    /// To play from the first frame drawn.
    Due,
    Playing(Instant),
}

impl StartView {
    /// `first_run` is that no project exists yet: the opening plays then, unless the OS asks for
    /// reduced motion.
    pub fn new(
        session: Entity<Session>,
        first_run: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let target = Target::New { folder: None };
        let composer = cx.new(|cx| Composer::new(session, target, cx));
        composer.update(cx, |c, cx| c.focus(window, cx));
        Self {
            composer,
            choosing_folder: false,
            folder_error: None,
            opening: if first_run && !cx.reduce_motion() {
                Opening::Due
            } else {
                Opening::Off
            },
        }
    }

    pub fn opening(&self) -> Opening {
        self.opening
    }

    /// Ends the opening where it is: the box is already there under it.
    pub fn skip(&mut self, cx: &mut Context<Self>) {
        if self.opening != Opening::Off {
            self.opening = Opening::Off;
            cx.notify();
        }
    }

    pub fn composer(&self) -> &Entity<Composer> {
        &self.composer
    }

    /// The folder the project will start on, if one is named.
    fn chosen(&self, cx: &Context<Self>) -> Option<String> {
        match self.composer.read(cx).target() {
            Target::New { folder } => folder.clone(),
            Target::Project(_) => None,
        }
    }

    fn pick_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.choosing_folder {
            return;
        }
        self.choosing_folder = true;
        self.folder_error = None;
        cx.notify();
        let chosen = crate::platform::choose_folder(cx, "Choose project folder");
        cx.spawn_in(window, async move |this, cx| {
            let chosen = chosen.await;
            let _ = this.update_in(cx, |view, window, cx| {
                view.choosing_folder = false;
                match chosen {
                    Ok(Some(path)) => {
                        let path = path.display().to_string();
                        view.composer.update(cx, |c, cx| {
                            c.set_folder(Some(path), cx);
                            c.focus(window, cx);
                        });
                    }
                    Ok(None) => {}
                    Err(e) => {
                        view.folder_error = Some(format!("Could not open folder picker: {e}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        self.folder_error = None;
        self.composer.update(cx, |c, cx| c.set_folder(None, cx));
        cx.notify();
    }

    fn folder_control(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let line = div()
            .mt(crate::theme::px(10.))
            .flex()
            .items_center()
            .gap(crate::theme::px(8.))
            .text_size(crate::theme::px(theme::TINY))
            .text_color(theme::dim());
        if self.choosing_folder {
            return line
                .debug_selector(|| "choosing-folder".into())
                .child("Choosing folder…")
                .into_any_element();
        }
        match self.chosen(cx) {
            Some(folder) => line
                .child(select::text(format!("On the existing folder {folder}")))
                .child(
                    crate::widgets::clickable("no-folder")
                        .debug_selector(|| "no-folder".into())
                        .on_click(cx.listener(|this, _, _, cx| this.clear(cx)))
                        .child("×"),
                )
                .into_any_element(),
            None => line
                .child(
                    crate::widgets::clickable("open-folder")
                        .debug_selector(|| "open-folder".into())
                        .on_click(cx.listener(|this, _, window, cx| this.pick_folder(window, cx)))
                        .child("Or start on an existing folder…"),
                )
                .when_some(self.folder_error.clone(), |d, e| {
                    d.child(div().text_color(theme::error()).child(select::text(e)))
                })
                .into_any_element(),
        }
    }
}

impl Render for StartView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let below = self.folder_control(cx);
        let now = Instant::now();
        let over = match self.opening {
            Opening::Off => None,
            Opening::Due => {
                self.opening = Opening::Playing(now);
                // Ends it once its last frame is drawn, so nothing is laid over the box after.
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(opening::LENGTH).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.opening == Opening::Playing(now) {
                            this.opening = Opening::Off;
                            cx.notify();
                        }
                    });
                })
                .detach();
                Some(now)
            }
            Opening::Playing(at) if now - at < opening::LENGTH => Some(at),
            Opening::Playing(_) => {
                self.opening = Opening::Off;
                None
            }
        };
        div()
            .size_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.skip(cx)),
            )
            .capture_key_down(cx.listener(|this, _, _, cx| this.skip(cx)))
            .child(first_run(
                self.composer.clone().into_any_element(),
                Some(below),
                over.map(|at| opening::overlay(at).into_any_element()),
            ))
    }
}
