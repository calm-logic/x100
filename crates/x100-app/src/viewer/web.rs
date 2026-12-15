use gpui::{AnyElement, Context, Entity, Window, canvas, div, prelude::*};
use x100_preview::{Command, Helper, Rect};

use super::reveal;
use super::text::TextView;
use crate::preview::PageHelper;
use crate::zoom::px;
use crate::{theme, widgets};

pub struct WebPage {
    name: String,
    html: String,
    helper: Option<Helper>,
    placed: Option<Rect>,
    failed: bool,
}

impl WebPage {
    pub fn new(name: &str, data: &[u8]) -> Self {
        Self {
            name: name.to_owned(),
            html: reveal::offline_html(&String::from_utf8_lossy(data)),
            helper: None,
            placed: None,
            failed: false,
        }
    }

    pub fn html(&self) -> &str {
        &self.html
    }

    fn file_url(&self) -> Option<String> {
        let path = reveal::temp_file(&self.name, self.html.as_bytes()).ok()?;
        url::Url::from_file_path(path).ok().map(String::from)
    }

    fn start(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Ok((program, parent)) = crate::preview::embedder(window, cx) else {
            self.failed = true;
            cx.notify();
            return;
        };
        let Some(url) = self.file_url() else {
            self.failed = true;
            cx.notify();
            return;
        };
        match Helper::start(&program, parent, x100_preview::Pages::Document, |_| {}) {
            Ok(mut helper) => {
                if let Err(e) = helper.send(&Command::Load { url }) {
                    log::warn!("the preview helper did not take the page: {e}");
                }
                self.helper = Some(helper);
            }
            Err(e) => {
                log::warn!(
                    "the preview helper {} did not start: {e}",
                    program.display()
                );
                self.failed = true;
                cx.notify();
            }
        }
    }

    pub fn hide(&mut self) {
        if let Some(helper) = &mut self.helper {
            let _ = helper.send(&Command::Hide);
        }
        self.placed = None;
    }

    fn place(&mut self, rect: Rect) {
        if self.placed == Some(rect) {
            return;
        }
        if let Some(helper) = &mut self.helper {
            let _ = helper.send(&Command::Place(rect));
            self.placed = Some(rect);
        }
    }
}

impl Render for WebPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.helper.is_none() && !self.failed {
            self.start(window, cx);
        }
        let this = cx.entity().downgrade();
        div()
            .debug_selector(|| "file-web".into())
            .size_full()
            .relative()
            .bg(theme::raised())
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let scale = window.scale_factor();
                        let device = |p: gpui::Pixels| (f32::from(p) * scale).round();
                        let rect = Rect {
                            x: device(bounds.origin.x) as i32,
                            y: device(bounds.origin.y) as i32,
                            width: device(bounds.size.width) as u32,
                            height: device(bounds.size.height) as u32,
                        };
                        let _ = this.update(cx, |v, _| v.place(rect));
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
    }
}

pub fn shown<V: 'static>(
    page: &Entity<WebPage>,
    source: &Entity<TextView>,
    cx: &mut Context<V>,
) -> AnyElement {
    if cx.try_global::<PageHelper>().is_some() && !page.read(cx).failed {
        return page.clone().into_any_element();
    }
    let open = page.downgrade();
    div()
        .debug_selector(|| "file-html-fallback".into())
        .size_full()
        .flex()
        .flex_col()
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(12.))
                .py(px(8.))
                .border_b_1()
                .border_color(theme::line())
                .child(
                    div()
                        .flex_1()
                        .text_size(px(theme::SMALL))
                        .text_color(theme::muted())
                        .child(
                            "This window cannot draw web pages here, so this is the page's source.",
                        ),
                )
                .child(
                    widgets::button("file-html-open", "Open in your browser")
                        .debug_selector(|| "file-html-open".into())
                        .on_click(move |_, _, cx| {
                            if let Some(url) = open.upgrade().and_then(|p| p.read(cx).file_url()) {
                                cx.open_url(&url);
                            }
                        }),
                ),
        )
        .child(div().flex_1().min_h_0().child(source.clone()))
        .into_any_element()
}
