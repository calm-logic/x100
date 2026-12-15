use gpui::{Context, KeystrokeEvent, Window};

use super::{MainPanel, Tab};

const CLOSE_WITH: (bool, bool) = if cfg!(target_os = "macos") {
    (false, true)
} else {
    (true, false)
};

impl MainPanel {
    pub(super) fn pressed(
        &mut self,
        event: &KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let session = self.session.read(cx);
        let is_covered = session.selected() != Some(self.project)
            || session.settings_open()
            || session.choosing_project
            || session.lightbox().is_some();
        if is_covered {
            return;
        }
        let typing = event.context_stack.iter().any(crate::input::takes_text);
        let keys = &event.keystroke;
        let is_escape = keys.key == "escape" && !keys.modifiers.modified();
        let focus_key = keys.key == "tab" && !keys.modifiers.control && !keys.modifiers.platform;
        if !focus_key
            && window
                .root::<crate::shell::Shell>()
                .flatten()
                .is_some_and(|shell| !shell.read(cx).tabs_visible())
        {
            return;
        }
        if is_escape && self.bar.is_dragging() {
            return self.cancel_drag(cx);
        }
        let in_terminal = |c: &gpui::KeyContext| c.contains(crate::term::TERMINAL);
        if keys.modifiers.alt
            || keys.modifiers.function
            || event.context_stack.iter().any(in_terminal)
        {
            return;
        }
        if is_escape {
            return self.escape(typing, window, cx);
        }
        if typing {
            return;
        }
        let held = (keys.modifiers.control, keys.modifiers.platform);
        let to = match (keys.key.as_str(), held, keys.modifiers.shift) {
            ("w", held, false) if held == CLOSE_WITH => {
                if let Some(shown) = self.strip.shown() {
                    self.close(shown, cx);
                }
                return;
            }
            ("tab", (false, false), false) => return window.focus_next(cx),
            ("tab", (false, false), true) => return window.focus_prev(cx),
            ("tab", (true, false), back) => self.strip.beyond(if back { -1 } else { 1 }),
            _ => None,
        };
        if let Some(to) = to {
            self.show(to, cx);
        }
    }

    fn escape(&mut self, typing: bool, window: &Window, cx: &mut Context<Self>) {
        if self.open_tab() == Some(Tab::Agents) {
            self.agents.update(cx, |a, cx| a.escape(typing, window, cx));
        }
    }
}
