use std::cell::Cell;
use std::path::PathBuf;

use gpui::{App, Global, KeyBinding, Pixels, Window, actions};

actions!(zoom, [ZoomIn, ZoomOut, ZoomReset]);

pub const LEVELS: [f32; 11] = [0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0];
const DEFAULT: f32 = 1.1;
const REM: f32 = 16.;

#[cfg(target_os = "macos")]
const KEYS: [&str; 5] = ["cmd-=", "cmd-+", "cmd-shift-=", "cmd--", "cmd-0"];
#[cfg(not(target_os = "macos"))]
const KEYS: [&str; 5] = ["ctrl-=", "ctrl-+", "ctrl-shift-=", "ctrl--", "ctrl-0"];

thread_local! {
    static LEVEL: Cell<f32> = const { Cell::new(DEFAULT) };
}

pub fn px(value: f32) -> Pixels {
    gpui::px(value * level())
}

pub fn level() -> f32 {
    LEVEL.with(Cell::get)
}

pub struct Zoom {
    file: Option<PathBuf>,
}

impl Global for Zoom {}

impl Zoom {
    pub fn here() -> Zoom {
        Zoom {
            file: dirs::config_local_dir().map(|d| d.join("x100").join("zoom")),
        }
    }

    pub fn at(file: PathBuf) -> Zoom {
        Zoom { file: Some(file) }
    }

    fn saved(&self) -> f32 {
        self.file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|level| level.is_finite())
            .map_or(DEFAULT, nearest)
    }

    fn save(&self, level: f32) {
        let Some(file) = &self.file else { return };
        let written = file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(file, format!("{level}\n")));
        if let Err(e) = written {
            ::log::warn!("could not remember the zoom in {}: {e}", file.display());
        }
    }
}

fn nearest(level: f32) -> f32 {
    LEVELS
        .into_iter()
        .min_by(|a, b| (a - level).abs().total_cmp(&(b - level).abs()))
        .unwrap_or(DEFAULT)
}

pub fn init(cx: &mut App) {
    cx.set_global(Zoom { file: None });
    let [larger, plus, shifted, smaller, reset] = KEYS;
    cx.bind_keys([
        KeyBinding::new(larger, ZoomIn, None),
        KeyBinding::new(plus, ZoomIn, None),
        KeyBinding::new(shifted, ZoomIn, None),
        KeyBinding::new(smaller, ZoomOut, None),
        KeyBinding::new(reset, ZoomReset, None),
    ]);
    cx.on_action(|_: &ZoomIn, cx| step(cx, 1));
    cx.on_action(|_: &ZoomOut, cx| step(cx, -1));
    cx.on_action(|_: &ZoomReset, cx| set(cx, DEFAULT));
}

pub fn remember(cx: &mut App, zoom: Zoom) {
    let level = zoom.saved();
    cx.set_global(zoom);
    set(cx, level);
}

fn step(cx: &mut App, by: isize) {
    let current = level();
    let at = LEVELS.iter().position(|l| *l == current).unwrap();
    let next = at.saturating_add_signed(by).min(LEVELS.len() - 1);
    set(cx, LEVELS[next]);
}

pub fn set(cx: &mut App, level: f32) {
    let level = nearest(level);
    LEVEL.with(|l| l.set(level));
    if let Some(zoom) = cx.try_global::<Zoom>() {
        zoom.save(level);
    }
    cx.defer(|cx| {
        for window in cx.windows() {
            let _ = window.update(cx, |_, window, _| apply(window));
        }
    });
}

pub fn apply(window: &mut Window) {
    window.set_rem_size(gpui::px(REM * level()));
    window.refresh();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_level_reads_back_as_the_nearest_step_within_the_bounds() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("x100").join("zoom");
        let zoom = Zoom::at(file.clone());
        assert_eq!(zoom.saved(), 1.1);
        zoom.save(1.0);
        assert_eq!(zoom.saved(), 1.0);
        zoom.save(1.5);
        assert_eq!(zoom.saved(), 1.5);
        std::fs::write(&file, "9\n").unwrap();
        assert_eq!(zoom.saved(), 2.0);
        std::fs::write(&file, "0.1\n").unwrap();
        assert_eq!(zoom.saved(), 0.5);
        std::fs::write(&file, "NaN").unwrap();
        assert_eq!(zoom.saved(), 1.1);
        std::fs::write(&file, "not a number\n").unwrap();
        assert_eq!(zoom.saved(), 1.1);
    }
}
