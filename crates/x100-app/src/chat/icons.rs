use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use crate::zoom::px;
use gpui::{Image, ImageFormat, IntoElement, ObjectFit, Styled, StyledImage, img};

const STROKE: &str = "#9b9ba1";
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
