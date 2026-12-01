//! Small line icons for the chat: one per kind of step in the chief's activity, the person beside
//! the count of agents, the fold under an expanded list, and the composer's maximize and restore.
//! Drawn as SVG in the muted text colour, since the app registers no icon assets.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use gpui::{Image, ImageFormat, IntoElement, ObjectFit, Styled, StyledImage, img, px};

/// What a step in the chief's activity did, which picks its icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepKind {
    Think,
    Read,
    Search,
    Run,
    Edit,
    Web,
    Talk,
    Team,
    Tool,
}

impl StepKind {
    /// The kind of a tool call from the verb `describe_tool_call` gave it.
    pub fn of_verb(verb: &str) -> StepKind {
        let lower = verb.to_ascii_lowercase();
        match lower.as_str() {
            "read" => StepKind::Read,
            "search" => StepKind::Search,
            "run" => StepKind::Run,
            "edit" | "write" => StepKind::Edit,
            "message" | "report" => StepKind::Talk,
            "delegate" | "hire" | "set up project" => StepKind::Team,
            _ if lower.contains("web") || lower.contains("fetch") => StepKind::Web,
            _ => StepKind::Tool,
        }
    }
}

const STROKE: &str = "#9b9ba1";

impl StepKind {
    fn paths(self) -> &'static str {
        match self {
            StepKind::Think => {
                r#"<path d="M12 3l1.8 5.2L19 10l-5.2 1.8L12 17l-1.8-5.2L5 10l5.2-1.8z"/><path d="M18.5 16.5l.7 1.8 1.8.7-1.8.7-.7 1.8-.7-1.8-1.8-.7 1.8-.7z"/>"#
            }
            StepKind::Read => {
                r#"<path d="M6 3h8l4 4v14H6z"/><path d="M14 3v4h4"/><path d="M9 12h6M9 16h6"/>"#
            }
            StepKind::Search => r#"<circle cx="10.5" cy="10.5" r="6"/><path d="M15 15l5.5 5.5"/>"#,
            StepKind::Run => {
                r#"<rect x="3" y="4.5" width="18" height="15" rx="2.5"/><path d="M7 9.5l3 2.5-3 2.5M12.5 15H17"/>"#
            }
            StepKind::Edit => r#"<path d="M15.5 4.5l4 4L9 19H5v-4z"/><path d="M13 7l4 4"/>"#,
            StepKind::Web => {
                r#"<circle cx="12" cy="12" r="8.5"/><path d="M3.5 12h17M12 3.5c2.6 2.4 2.6 14.6 0 17M12 3.5c-2.6 2.4-2.6 14.6 0 17"/>"#
            }
            StepKind::Talk => r#"<path d="M4 5h16v11H10l-4 3.5V16H4z"/>"#,
            StepKind::Team => {
                r#"<circle cx="9" cy="8.5" r="3"/><path d="M3.5 19c.6-3.3 2.6-5 5.5-5s4.9 1.7 5.5 5"/><circle cx="16.5" cy="9.5" r="2.3"/><path d="M15.5 14.3c2.6-.2 4.4 1.3 5 4.2"/>"#
            }
            StepKind::Tool => {
                r#"<circle cx="12" cy="12" r="3"/><path d="M12 3v3M12 18v3M3 12h3M18 12h3M5.6 5.6l2.1 2.1M16.3 16.3l2.1 2.1M5.6 18.4l2.1-2.1M16.3 7.7l2.1-2.1"/>"#
            }
        }
    }
}

const PERSON: &str =
    r#"<circle cx="12" cy="8" r="3.5"/><path d="M5 20c.8-4 3.4-6 7-6s6.2 2 7 6"/>"#;
const MAXIMIZE: &str = r#"<path d="M14 4h6v6M10 20H4v-6M20 4l-6.5 6.5M4 20l6.5-6.5"/>"#;
const FOLD: &str = r#"<path d="M6 15l6-6 6 6"/>"#;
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

/// The icon of a kind of step, `size` pixels square.
pub fn step(kind: StepKind, size: f32) -> impl IntoElement {
    icon(kind.paths(), size)
}

/// A person, beside a count of agents.
pub fn person(size: f32) -> impl IntoElement {
    icon(PERSON, size)
}

/// Arrows out, to make the box larger.
pub fn maximize(size: f32) -> impl IntoElement {
    icon(MAXIMIZE, size)
}

/// A chevron pointing up, to fold a list.
pub fn fold(size: f32) -> impl IntoElement {
    icon(FOLD, size)
}

/// Arrows in, to bring the box back to the size of its text.
pub fn restore(size: f32) -> impl IntoElement {
    icon(RESTORE, size)
}

/// A line icon drawn from SVG `paths` in the same stroke, for views outside the chat.
pub(crate) fn drawn(paths: &'static str, size: f32) -> impl IntoElement {
    icon(paths, size)
}
