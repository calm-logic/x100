use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use crate::zoom::px;
use gpui::{
    Bounds, Image, ImageFormat, IntoElement, ObjectFit, ParentElement, PathBuilder, Pixels, Styled,
    StyledImage, canvas, div, img, point,
};

use crate::theme;

const STROKE: &str = "#9b9ba1";
pub(crate) const CLOSE: &str = r#"<path d="M18 6 6 18M6 6l12 12"/>"#;
pub(crate) const COPY: &str = r#"<rect x="8.5" y="8.5" width="12" height="12" rx="2"/><path d="M15.5 8.5V5.5a2 2 0 0 0-2-2h-8a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h3"/>"#;
pub(crate) const DOWN: &str = r#"<path d="M12 5v14M6 13l6 6 6-6"/>"#;
pub(crate) const UP: &str = r#"<path d="M12 19V5M6 11l6-6 6 6"/>"#;
pub(crate) const FILE: &str = r#"<path d="M14 3H6.5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h11a2 2 0 0 0 2-2V8.5z"/><path d="M14 3v5.5h5.5"/>"#;
pub(crate) const FILE_ADD: &str = r#"<path d="M14 3H6.5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h11a2 2 0 0 0 2-2V8.5z"/><path d="M14 3v5.5h5.5M12 11.5v6M9 14.5h6"/>"#;
pub(crate) const FOLDER: &str =
    r#"<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>"#;
pub(crate) const FOLDER_ADD: &str = r#"<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/><path d="M12 10v6M9 13h6"/>"#;
pub(crate) const OPEN: &str =
    r#"<path d="M15 3h6v6M10 14 21 3M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/>"#;
pub(crate) const REPLY: &str = r#"<path d="m10 5-7 6 7 6M3 11h9c5 0 8 2 9 8"/>"#;
pub(crate) const WORK: &str =
    r#"<path d="m10 12-7 7a1.5 1.5 0 0 0 2 2l7-7M7 5l4-2 3 1 6 6-3 3-2-2-2 2-4-4 2-2z"/>"#;
pub(crate) const TERMINAL: &str = r#"<rect x="3" y="4.5" width="18" height="15" rx="2"/><path d="M7 9.5l3 2.5-3 2.5M12.5 15h4.5"/>"#;
pub(crate) const SOURCE: &str = r#"<path d="m8 6-6 6 6 6M16 6l6 6-6 6"/>"#;
const MAXIMIZE: &str = r#"<path d="M14 4h6v6M10 20H4v-6M20 4l-6.5 6.5M4 20l6.5-6.5"/>"#;
const RESTORE: &str = r#"<path d="M20 10h-6V4M4 14h6v6M14 10l6.5-6.5M10 14l-6.5 6.5"/>"#;

fn image(paths: &'static str) -> Arc<Image> {
    static IMAGES: Mutex<BTreeMap<&'static str, Arc<Image>>> = Mutex::new(BTreeMap::new());
    let mut images = IMAGES.lock().unwrap_or_else(|e| e.into_inner());
    images
        .entry(paths)
        .or_insert_with(|| {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="{STROKE}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{paths}</svg>"#
            );
            Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()))
        })
        .clone()
}

fn icon(paths: &'static str, size: f32) -> impl IntoElement {
    img(image(paths))
        .flex_none()
        .size(px(size))
        .object_fit(ObjectFit::Contain)
}

pub fn maximize(size: f32) -> impl IntoElement {
    icon(MAXIMIZE, size)
}

pub fn restore(size: f32) -> impl IntoElement {
    icon(RESTORE, size)
}

pub(crate) fn drawn(paths: &'static str, size: f32) -> impl IntoElement {
    icon(paths, size)
}

pub(crate) fn plus(size: f32) -> impl IntoElement {
    div().size(px(size)).child(
        canvas(
            |_, _, _| (),
            |bounds: Bounds<Pixels>, (), window, _| {
                let s = f32::from(bounds.size.width.min(bounds.size.height));
                let o = bounds.origin;
                let at = |x: f32, y: f32| point(o.x + gpui::px(x * s), o.y + gpui::px(y * s));
                let colour = theme::text();
                let stroke = px(1.6);

                let mut vertical = PathBuilder::stroke(stroke);
                vertical.move_to(at(0.50, 0.18));
                vertical.line_to(at(0.50, 0.82));
                if let Ok(path) = vertical.build() {
                    window.paint_path(path, colour);
                }

                let mut horizontal = PathBuilder::stroke(stroke);
                horizontal.move_to(at(0.18, 0.50));
                horizontal.line_to(at(0.82, 0.50));
                if let Ok(path) = horizontal.build() {
                    window.paint_path(path, colour);
                }
            },
        )
        .size_full(),
    )
}

pub(crate) fn send_arrow(busy: bool) -> impl IntoElement {
    let colour = if busy { theme::muted() } else { theme::text() };
    div().size(px(14.)).child(
        canvas(
            |_, _, _| (),
            move |bounds: Bounds<Pixels>, (), window, _| {
                let s = f32::from(bounds.size.width.min(bounds.size.height));
                let o = bounds.origin;
                let at = |x: f32, y: f32| point(o.x + gpui::px(x * s), o.y + gpui::px(y * s));
                let stroke = px(1.7);

                let mut shaft = PathBuilder::stroke(stroke);
                shaft.move_to(at(0.50, 0.84));
                shaft.line_to(at(0.50, 0.18));
                if let Ok(path) = shaft.build() {
                    window.paint_path(path, colour);
                }

                let mut head = PathBuilder::stroke(stroke);
                head.move_to(at(0.20, 0.46));
                head.line_to(at(0.50, 0.16));
                head.line_to(at(0.80, 0.46));
                if let Ok(path) = head.build() {
                    window.paint_path(path, colour);
                }
            },
        )
        .size_full(),
    )
}
