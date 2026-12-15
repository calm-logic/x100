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
    pub(crate) fn lead_orb(
        session: &crate::session::Session,
        project: x100_core::id::ProjectId,
        header: Option<&x100_client::thread_view::Header>,
    ) -> gpui::Stateful<gpui::Div> {
        use x100_core::agent::AgentState;
        let status = session
            .project(project, |p, d| {
                let Some(lead) = p.project().map(|p| p.lead) else {
                    return Status::Inactive;
                };
                let waiting = x100_client::waiting::open(p, d).iter().any(|w| {
                    w.agent().is_none_or(|a| a == lead)
                        && session.acknowledgements.needs_attention(project, &w.kind)
                });
                let working = p
                    .agent(lead)
                    .is_some_and(|a| a.state == AgentState::Working);
                Status::of(waiting, working)
            })
            .unwrap_or(Status::Inactive);
        let details = header.map_or(["", ""], |h| [h.model.as_str(), h.status.as_str()]);
        status
            .orb(
                "lead-status",
                &details,
                format!("lead-status-{}", status.label()),
                false,
            )
            .debug_selector(|| "lead-orb".into())
    }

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
