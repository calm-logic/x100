use gpui::{Hsla, Rgba, rgb, rgba};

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
    rgb(0xd6d6da)
}
pub const MUTED: u32 = 0xbcbcc4;
pub fn muted() -> Rgba {
    rgb(MUTED)
}
pub fn dim() -> Rgba {
    rgb(0xa6a6ae)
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
pub fn transparent() -> Hsla {
    gpui::transparent_black()
}

pub const FONT: &str = "Geist";
pub const MONO: &str = "Geist Mono";

pub const SIDEBAR_WIDTH: f32 = 170.;
pub const CHAT_SHARE: f32 = 0.8 / 2.3;
pub const TEXT: f32 = 14.5;
pub const SMALL: f32 = 13.;
pub const TINY: f32 = 12.;
pub const ROW_TEXT: f32 = 15.;
pub const INTERACTIVE_IDLE_OPACITY: f32 = 0.85;

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(rgb: Rgba) -> f32 {
        let linear = |c: f32| ((c + 0.055) / 1.055).powf(2.4);
        linear(rgb.r) * 0.2126 + linear(rgb.g) * 0.7152 + linear(rgb.b) * 0.0722
    }

    #[test]
    fn even_the_dimmest_idle_text_is_legible_on_message_and_panel_backgrounds() {
        for background in [bg(), raised(), mine(), theirs()] {
            let foreground = Rgba {
                a: INTERACTIVE_IDLE_OPACITY,
                ..dim()
            };
            let contrast =
                (luminance(background.blend(foreground)) + 0.05) / (luminance(background) + 0.05);
            assert!(contrast >= 4.5, "{background:?}: {contrast}");
        }
        for pair in [dim(), muted(), body(), text()].windows(2) {
            assert!(luminance(pair[0]) < luminance(pair[1]));
        }
    }
}
