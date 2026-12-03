//! Small line icons for the chat: one per kind of step in the chief's activity, the person beside
//! the count of agents, the fold under an expanded list, and the composer's maximize and restore.
//! Drawn as SVG in the muted text colour, since the app registers no icon assets.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use gpui::{Image, ImageFormat, IntoElement, ObjectFit, Styled, StyledImage, img, px};

const STROKE: &str = "#9b9ba1";
const MAXIMIZE: &str = r#"<path d="M14 4h6v6M10 20H4v-6M20 4l-6.5 6.5M4 20l6.5-6.5"/>"#;
const RESTORE: &str = r#"<path d="M20 10h-6V4M4 14h6v6M14 10l6.5-6.5M10 14l-6.5 6.5"/>"#;

/// The icon drawn from `paths`, made once.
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

/// Arrows out, to make the box larger.
pub fn maximize(size: f32) -> impl IntoElement {
    icon(MAXIMIZE, size)
}

/// Arrows in, to bring the box back to the size of its text.
pub fn restore(size: f32) -> impl IntoElement {
    icon(RESTORE, size)
}

/// A line icon drawn from SVG `paths` in the same stroke, for views outside the chat.
pub(crate) fn drawn(paths: &'static str, size: f32) -> impl IntoElement {
    icon(paths, size)
}
