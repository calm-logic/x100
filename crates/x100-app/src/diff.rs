use gpui::{Div, ListState, Rgba, Window, div, prelude::*};
use x100_core::review::LineKind;

use crate::zoom::px;
use crate::{select, theme};

pub(crate) const LINE_INSET: f32 = 14. * 2. + 42. * 2. + 14.;
pub(crate) const COLUMNS_BEFORE_LAYOUT: usize = 60;
pub(crate) const MORE: &str = r#"<circle cx="5.5" cy="12" r="1.2"/><circle cx="12" cy="12" r="1.2"/><circle cx="18.5" cy="12" r="1.2"/>"#;
pub(crate) const PREVIOUS: &str = r#"<path d="M14.5 6l-6 6 6 6"/>"#;
pub(crate) const NEXT: &str = r#"<path d="M9.5 6l6 6-6 6"/>"#;

pub(crate) fn columns(list: &ListState, window: &Window) -> Option<usize> {
    let width = list.viewport_bounds().size.width;
    if width <= px(0.) {
        return None;
    }
    let ts = window.text_system();
    let font = ts.resolve_font(&gpui::font(theme::MONO));
    let advance = ts.advance(font, px(theme::SMALL), 'm').ok()?.width;
    (advance > px(0.)).then(|| ((width - px(LINE_INSET)) / advance).floor().max(8.) as usize)
}

fn mono() -> Div {
    div()
        .font_family(theme::MONO)
        .text_size(px(theme::SMALL))
        .whitespace_nowrap()
}

pub(crate) fn hunk(header: String) -> Div {
    mono()
        .px(px(14.))
        .py(px(2.))
        .text_color(theme::dim())
        .bg(gpui::rgb(0x141418))
        .child(select::text(header))
}

pub(crate) fn tint(kind: LineKind) -> Rgba {
    match kind {
        LineKind::Added => gpui::rgba(0x2ea04326),
        LineKind::Removed => gpui::rgba(0xf8514926),
        LineKind::Context => gpui::rgba(0x00000000),
    }
}

pub(crate) fn line(
    selector: &str,
    kind: LineKind,
    old: Option<u32>,
    new: Option<u32>,
    pieces: Vec<String>,
) -> Vec<Div> {
    let mark = match kind {
        LineKind::Added => "+",
        LineKind::Removed => "\u{2212}",
        LineKind::Context => " ",
    };
    let number = |n: Option<u32>| {
        div()
            .flex_none()
            .w(px(42.))
            .text_color(theme::dim())
            .child(n.map(|n| n.to_string()).unwrap_or_default())
    };
    pieces
        .into_iter()
        .enumerate()
        .map(|(k, piece)| {
            let selector = format!("{selector}-row-{k}");
            let first = k == 0;
            mono()
                .debug_selector(move || selector.clone())
                .w_full()
                .flex()
                .child(number(old.filter(|_| first)))
                .child(number(new.filter(|_| first)))
                .child(
                    div()
                        .flex_none()
                        .w(px(14.))
                        .child(if first { mark } else { " " }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .child(select::label(piece)),
                )
        })
        .collect()
}
