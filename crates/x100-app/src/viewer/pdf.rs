use std::sync::Arc;

use gpui::{Context, ObjectFit, Task, Window, div, img, prelude::*};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};

use super::picture::Picture;
use crate::session::Session;
use crate::theme;
use crate::zoom::px;

const RENDER_SCALE: f32 = 1.5;
const ZOOMS: [f32; 7] = [0.5, 0.75, 1., 1.25, 1.5, 2., 3.];

pub fn pages(name: &str, bytes: Vec<u8>) -> Result<Vec<Picture>, String> {
    let pdf = Pdf::new(bytes).map_err(|e| format!("could not read {name} as a PDF: {e:?}"))?;
    let cache = RenderCache::new();
    let settings = InterpreterSettings::default();
    let pixmap = PixmapSettings {
        x_scale: RENDER_SCALE,
        y_scale: RENDER_SCALE,
        bg_color: WHITE,
    };
    pdf.pages()
        .iter()
        .enumerate()
        .map(|(i, page)| {
            let drawn = hayro::render(page, &cache, &settings, &RenderSettings::default(), &pixmap);
            let (width, height) = (u32::from(drawn.width()), u32::from(drawn.height()));
            let rgba = drawn.data_as_u8_slice().to_vec();
            Picture::from_rgba(format!("{name}, page {}", i + 1), width, height, rgba)
                .ok_or_else(|| format!("page {} of {name} has no pixels", i + 1))
        })
        .collect()
}

pub struct PdfView {
    name: String,
    pages: Option<Result<Vec<Picture>, String>>,
    zoom: usize,
    session: gpui::Entity<Session>,
    _render: Task<()>,
}

impl PdfView {
    pub fn new(
        session: gpui::Entity<Session>,
        name: String,
        bytes: Vec<u8>,
        cx: &mut Context<Self>,
    ) -> Self {
        let render = {
            let name = name.clone();
            cx.spawn(async move |this, cx| {
                let pages = cx
                    .background_executor()
                    .spawn(async move { pages(&name, bytes) })
                    .await;
                let _ = this.update(cx, |v, cx| {
                    v.pages = Some(pages);
                    cx.notify();
                });
            })
        };
        Self {
            name,
            pages: None,
            zoom: 2,
            session,
            _render: render,
        }
    }

    pub fn page_count(&self) -> Option<usize> {
        match &self.pages {
            Some(Ok(pages)) => Some(pages.len()),
            _ => None,
        }
    }

    pub fn page(&self, at: usize) -> Option<&Picture> {
        match &self.pages {
            Some(Ok(pages)) => pages.get(at),
            _ => None,
        }
    }

    pub fn zoom_by(&mut self, step: isize, cx: &mut Context<Self>) {
        self.zoom = self.zoom.saturating_add_signed(step).min(ZOOMS.len() - 1);
        cx.notify();
    }

    fn bar(&self, count: usize, cx: &mut Context<Self>) -> gpui::Div {
        let zoom = ZOOMS[self.zoom];
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(12.))
            .py(px(6.))
            .text_size(px(theme::SMALL))
            .text_color(theme::muted())
            .child(
                div()
                    .debug_selector(|| "pdf-pages".into())
                    .flex_1()
                    .child(format!("{count} page{}", if count == 1 { "" } else { "s" })),
            )
            .child(
                crate::widgets::icon_button("pdf-zoom-out", "Zoom out", false)
                    .child("\u{2212}")
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_by(-1, cx))),
            )
            .child(format!("{}%", (zoom * 100.).round()))
            .child(
                crate::widgets::icon_button("pdf-zoom-in", "Zoom in", false)
                    .child("+")
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_by(1, cx))),
            )
    }
}

impl Render for PdfView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pages = match &self.pages {
            None => {
                return div()
                    .p(px(16.))
                    .text_color(theme::muted())
                    .child(format!("Drawing {}\u{2026}", self.name))
                    .into_any_element();
            }
            Some(Err(why)) => {
                return div()
                    .p(px(16.))
                    .text_color(theme::error())
                    .child(why.clone())
                    .into_any_element();
            }
            Some(Ok(pages)) => pages.clone(),
        };
        let zoom = ZOOMS[self.zoom] / RENDER_SCALE;
        let all: Arc<Vec<Picture>> = Arc::new(pages.clone());
        let session = self.session.clone();
        div()
            .debug_selector(|| "pdf-view".into())
            .size_full()
            .flex()
            .flex_col()
            .child(self.bar(pages.len(), cx))
            .child(
                div()
                    .id("pdf-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_scroll()
                    .bg(gpui::rgb(0x0a0a0b))
                    .p(px(12.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(12.))
                    .children(pages.iter().enumerate().map(|(i, page)| {
                        let (all, session) = (all.clone(), session.clone());
                        div()
                            .id(("pdf-page", i))
                            .debug_selector(move || format!("pdf-page-{}", i + 1))
                            .flex_none()
                            .cursor_pointer()
                            .w(px(page.width as f32 * zoom))
                            .h(px(page.height as f32 * zoom))
                            .child(
                                img(page.image.clone())
                                    .size_full()
                                    .object_fit(ObjectFit::Fill),
                            )
                            .on_click(move |_, window, cx| {
                                crate::lightbox::open(&session, all.to_vec(), i, window, cx)
                            })
                    })),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub const SAMPLE: &[u8] = include_bytes!("../../tests/data/sample.pdf");

    #[test]
    fn a_pdf_gives_its_page_count_and_a_first_page_that_is_not_blank() {
        let drawn = pages("sample.pdf", SAMPLE.to_vec()).unwrap();
        assert_eq!(drawn.len(), 2);
        let first = &drawn[0];
        assert!(first.width > 100 && first.height > 100);
        let frame = first.image.as_bytes(0).unwrap();
        let ink = frame
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0] < 200 || p[1] < 200 || p[2] < 200)
            .count();
        assert!(
            ink > 200,
            "text, a drawing and an image put ink on the page: {ink}"
        );
        let coloured = frame
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0].abs_diff(p[2]) > 80)
            .count();
        assert!(
            coloured > 50,
            "the drawing and the image are in colour: {coloured}"
        );
        assert!(pages("x.pdf", b"%PDF-1.4 broken".to_vec()).is_err());
    }
}
