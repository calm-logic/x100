//! The desktop app's browser-style zoom.
//!
//! Zoom is an app preference rather than a daemon setting: it belongs to the builder's local
//! window and is shared by every project opened in that app. The keystroke interceptor runs before
//! focused inputs and terminal key handling, so the browser shortcuts never become text or shell
//! input.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use gpui::{App, Global, Keystroke, KeystrokeEvent, Subscription, UpdateGlobal};

pub const MIN_PERCENT: u16 = 70;
pub const MAX_PERCENT: u16 = 200;
pub const DEFAULT_PERCENT: u16 = 100;
pub const STEP_PERCENT: u16 = 10;

static PERCENT: AtomicU32 = AtomicU32::new(DEFAULT_PERCENT as u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    In,
    Out,
    Reset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Level(u16);

impl Level {
    pub const fn new(percent: u16) -> Self {
        Self(if percent < MIN_PERCENT {
            MIN_PERCENT
        } else if percent > MAX_PERCENT {
            MAX_PERCENT
        } else {
            percent
        })
    }

    pub const fn percent(self) -> u16 {
        self.0
    }

    pub const fn factor(self) -> f32 {
        self.0 as f32 / DEFAULT_PERCENT as f32
    }

    pub const fn apply(self, action: Action) -> Self {
        match action {
            Action::In => Self::new(self.0.saturating_add(STEP_PERCENT)),
            Action::Out => Self::new(self.0.saturating_sub(STEP_PERCENT)),
            Action::Reset => Self::new(DEFAULT_PERCENT),
        }
    }
}

/// Reads the shortcut before GPUI dispatches it to the focused editor, composer or terminal.
pub fn action(event: &KeystrokeEvent) -> Option<Action> {
    action_for(&event.keystroke)
}

pub fn action_for(key: &Keystroke) -> Option<Action> {
    let modifiers = key.modifiers;
    let primary = if cfg!(target_os = "macos") {
        modifiers.platform && !modifiers.control
    } else {
        modifiers.control && !modifiers.platform
    };
    if !primary || modifiers.alt || modifiers.function {
        return None;
    }

    match key.key.as_str() {
        "=" | "+" | "add" | "kp_add" | "numpad_add" => Some(Action::In),
        "-" | "subtract" | "kp_subtract" | "numpad_subtract" => Some(Action::Out),
        "0" | "kp_0" | "numpad_0" => Some(Action::Reset),
        _ => None,
    }
}

/// The current scale used by all app pixel lengths, including text sizes and layout gaps.
pub fn factor() -> f32 {
    Level::new(PERCENT.load(Ordering::Relaxed) as u16).factor()
}

pub fn percent() -> u16 {
    Level::new(PERCENT.load(Ordering::Relaxed) as u16).percent()
}

#[derive(Debug)]
pub struct State {
    level: Level,
    path: PathBuf,
    // Keeping this subscription in the global keeps the interceptor alive for the app lifetime.
    _interceptor: Subscription,
}

impl Global for State {}

impl State {
    pub fn level(&self) -> Level {
        self.level
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Installs the app-wide interceptor and loads the local preference.
pub fn install(cx: &mut App) {
    install_at(cx, preference_path());
}

/// Installs the controller at an explicit path. The app uses [`install`]; the explicit form keeps
/// GPUI tests isolated from a developer's real preference.
pub fn install_at(cx: &mut App, path: impl Into<PathBuf>) {
    let path = path.into();
    let level = load(&path);
    PERCENT.store(level.percent() as u32, Ordering::Relaxed);
    let interceptor = cx.intercept_keystrokes(|event, _window, cx| {
        let Some(action) = action(event) else {
            return;
        };
        State::update_global(cx, |state, _| {
            state.level = state.level.apply(action);
            PERCENT.store(state.level.percent() as u32, Ordering::Relaxed);
            let _ = save(&state.path, state.level);
        });
        cx.refresh_windows();
        cx.stop_propagation();
    });
    cx.set_global(State {
        level,
        path,
        _interceptor: interceptor,
    });
}

pub fn preference_path() -> PathBuf {
    if cfg!(target_os = "macos") {
        return home().join("Library/Application Support/x100/zoom");
    }
    if cfg!(target_os = "windows") {
        return std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(home)
            .join("x100/zoom");
    }
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"))
        .join("x100/zoom")
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn load(path: &Path) -> Level {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| text.trim().parse::<u16>().ok())
        .map(Level::new)
        .unwrap_or(Level::new(DEFAULT_PERCENT))
}

pub fn save(path: &Path, level: Level) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, level.percent().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Keystroke;

    fn key(source: &'static str) -> Keystroke {
        Keystroke::parse(source).unwrap()
    }

    #[test]
    fn levels_step_and_clamp() {
        assert_eq!(
            Level::new(MIN_PERCENT).apply(Action::Out).percent(),
            MIN_PERCENT
        );
        assert_eq!(
            Level::new(MAX_PERCENT).apply(Action::In).percent(),
            MAX_PERCENT
        );
        assert_eq!(
            Level::new(130).apply(Action::Reset).percent(),
            DEFAULT_PERCENT
        );
    }

    #[test]
    fn shortcuts_include_shifted_and_keypad_forms() {
        assert_eq!(action_for(&key("ctrl-= ".trim())), Some(Action::In));
        assert_eq!(action_for(&key("ctrl-shift-= ".trim())), Some(Action::In));
        assert_eq!(action_for(&key("ctrl-add")), Some(Action::In));
        assert_eq!(action_for(&key("ctrl--")), Some(Action::Out));
        assert_eq!(action_for(&key("ctrl-subtract")), Some(Action::Out));
        assert_eq!(action_for(&key("ctrl-0")), Some(Action::Reset));
        assert_eq!(action_for(&key("ctrl-numpad_0")), Some(Action::Reset));
    }

    #[test]
    fn preference_round_trips_and_invalid_values_reset() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("zoom");
        assert_eq!(load(&path).percent(), DEFAULT_PERCENT);
        save(&path, Level::new(170)).unwrap();
        assert_eq!(load(&path).percent(), 170);
        std::fs::write(&path, "not-a-percent").unwrap();
        assert_eq!(load(&path).percent(), DEFAULT_PERCENT);
        std::fs::write(&path, "999").unwrap();
        assert_eq!(load(&path).percent(), MAX_PERCENT);
    }
}
