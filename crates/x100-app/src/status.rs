use std::time::Duration;

use gpui::{Div, ElementId, Rgba, Stateful, div, prelude::*};

use crate::zoom::px;
use crate::{theme, widgets};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Working,
    Stuck,
    Inactive,
}

impl Status {
    pub(crate) fn of(attention: bool, working: bool) -> Self {
        match (attention, working) {
            (true, _) => Self::Stuck,
            (_, true) => Self::Working,
            _ => Self::Inactive,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Working => "Working",
            Self::Stuck => "Stuck",
            Self::Inactive => "Inactive",
        }
    }

    fn colour(self) -> Rgba {
        match self {
            Self::Working => theme::live(),
            Self::Stuck => theme::ask(),
            Self::Inactive => theme::dim(),
        }
    }

    pub(crate) fn orb(
        self,
        id: impl Into<ElementId>,
        details: &[&str],
        selector: String,
        clickable: bool,
    ) -> Stateful<Div> {
        let mut tip = vec![self.label()];
        tip.extend(details.iter().copied().filter(|s| !s.is_empty()));
        let tip = tip.join(" · ");
        div()
            .id(id)
            .flex_none()
            .size(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .when(clickable, |d| {
                d.cursor_pointer()
                    .rounded(px(7.))
                    .hover(|s| s.bg(theme::hover()))
            })
            .tooltip_show_delay(Duration::from_millis(160))
            .tooltip(move |_, cx| cx.new(|_| widgets::HoverTip(tip.clone().into())).into())
            .child(widgets::dot(7., self.colour()).debug_selector(move || selector.clone()))
    }
}
