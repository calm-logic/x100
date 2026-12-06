use gpui::{Hsla, Rgba, rgb, rgba};
use x100_core::appearance::Hue;

pub fn bg() -> Rgba {
    rgb(0x0e0e10)
}
pub fn raised() -> Rgba {
    rgb(0x161618)
}
pub fn line() -> Rgba {
    rgba(0xffffff24)
}
pub fn selected() -> Rgba {
    rgba(0xffffff1a)
}
pub fn selection() -> Rgba {
    rgba(0x58a6ff55)
}
pub fn hover() -> Rgba {
    rgba(0xffffff0d)
}
pub fn text() -> Rgba {
    rgb(0xffffff)
}
pub fn body() -> Rgba {
    rgb(0xc9c9ce)
}
pub fn muted() -> Rgba {
    rgb(0x9b9ba1)
}
pub fn dim() -> Rgba {
    rgb(0x6c6c70)
}
pub fn live() -> Rgba {
    rgb(0x2fd27a)
}
pub fn ask() -> Rgba {
    rgb(0xd4bf7b)
}
pub fn error() -> Rgba {
    rgb(0xff6b62)
}
pub fn mine() -> Rgba {
    rgb(0x2c2c30)
}
pub fn theirs() -> Rgba {
    rgb(0x1c1c1e)
}
pub fn meter_track() -> Rgba {
    rgba(0xffffff24)
}
pub fn pip_off() -> Rgba {
    rgba(0xffffff1f)
}
pub fn pip_in() -> Rgba {
    rgba(0xffffff66)
}
pub fn link() -> Rgba {
    rgb(0x58a6ff)
}
pub fn code() -> Rgba {
    rgb(0xffa657)
}
pub fn hue(h: Option<Hue>) -> Rgba {
    match h {
        None => text(),
        Some(Hue::Red) => rgb(0xff6b6b),
        Some(Hue::Orange) => rgb(0xff9f45),
        Some(Hue::Yellow) => rgb(0xf5d150),
        Some(Hue::Green) => rgb(0x5ad48a),
        Some(Hue::Teal) => rgb(0x3fd0c9),
        Some(Hue::Blue) => rgb(0x5aa9ff),
        Some(Hue::Violet) => rgb(0xa78bfa),
        Some(Hue::Pink) => rgb(0xf472b6),
    }
}
pub fn transparent() -> Hsla {
    gpui::transparent_black()
}

pub const FONT: &str = "Inter";
pub const MONO: &str = if cfg!(target_os = "macos") {
    "Menlo"
} else if cfg!(target_os = "windows") {
    "Consolas"
} else {
    "DejaVu Sans Mono"
};

pub const SIDEBAR_WIDTH: f32 = 170.;
pub const CHAT_SHARE: f32 = 0.8 / 2.3;
pub const TEXT: f32 = 14.5;
pub const SMALL: f32 = 13.;
pub const TINY: f32 = 12.;
pub const ROW_TEXT: f32 = 15.;
pub const INTERACTIVE_IDLE_OPACITY: f32 = 0.62;
