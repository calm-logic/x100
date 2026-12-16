use gpui::{
    ElementId, FocusHandle, KeyDownEvent, Role, ScrollStrategy, SharedString, Stateful,
    UniformListScrollHandle, div, prelude::*,
};

use crate::widgets::CONTROL;
use crate::zoom::px;
use crate::{input, theme};

const PAGE: usize = 10;

#[derive(Default)]
pub(crate) struct Choice {
    at: usize,
    scroll: UniformListScrollHandle,
}

impl Choice {
    pub fn at(&self) -> usize {
        self.at
    }

    pub fn scroll(&self) -> &UniformListScrollHandle {
        &self.scroll
    }

    pub fn choose(&mut self, at: usize) {
        self.at = at;
        self.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
    }

    pub fn step(&mut self, key: &str, count: usize) -> bool {
        let Some(last) = count.checked_sub(1) else {
            return false;
        };
        let to = match key {
            "down" => self.at + 1,
            "up" => self.at.saturating_sub(1),
            "pagedown" => self.at + PAGE,
            "pageup" => self.at.saturating_sub(PAGE),
            "home" => 0,
            "end" => last,
            _ => return false,
        };
        self.choose(to.min(last));
        true
    }
}

pub(crate) fn plain_key(event: &KeyDownEvent) -> Option<&str> {
    let stroke = &event.keystroke;
    (!stroke.modifiers.modified()).then_some(stroke.key.as_str())
}

pub(crate) fn option(
    id: impl Into<ElementId>,
    label: SharedString,
    (at, count): (usize, usize),
    chosen: bool,
) -> Stateful<gpui::Div> {
    let row = div()
        .id(id)
        .role(Role::ListBoxOption)
        .aria_label(label)
        .aria_position_in_set(at + 1)
        .aria_size_of_set(count)
        .aria_selected(chosen)
        .cursor_pointer()
        .w_full()
        .flex()
        .items_center()
        .text_size(px(theme::SMALL))
        .text_color(theme::body())
        .hover(|s| s.bg(theme::hover()).text_color(theme::text()));
    if chosen {
        row.bg(theme::selected())
            .text_color(theme::text())
            .aria_active_descendant()
    } else {
        row
    }
}

pub(crate) fn pane(target: Stateful<gpui::Div>, focus: &FocusHandle) -> Stateful<gpui::Div> {
    target
        .track_focus(focus)
        .key_context(CONTROL)
        .border_1()
        .border_color(theme::transparent())
        .focus_visible(|s| s.border_color(theme::line()))
        .on_action(|_: &input::NextControl, window, cx| window.focus_next(cx))
        .on_action(|_: &input::PreviousControl, window, cx| window.focus_prev(cx))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choice_moves_by_key_and_stops_at_both_ends() {
        let mut choice = Choice::default();
        let mut at_after = |key: &str, count| {
            let moved = choice.step(key, count);
            (moved, choice.at())
        };
        assert_eq!(at_after("up", 25), (true, 0));
        assert_eq!(at_after("down", 25), (true, 1));
        assert_eq!(at_after("pagedown", 25), (true, 11));
        assert_eq!(at_after("end", 25), (true, 24));
        assert_eq!(at_after("down", 25), (true, 24));
        assert_eq!(at_after("pageup", 25), (true, 14));
        assert_eq!(at_after("home", 25), (true, 0));
        assert_eq!(at_after("a", 25), (false, 0));
        assert_eq!(at_after("down", 0), (false, 0));
    }
}
