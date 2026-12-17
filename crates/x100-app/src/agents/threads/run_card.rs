use gpui::{FontWeight, div, prelude::*};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::thread::ThreadKey;

use super::draw::shine;
use crate::chat::{ProviderGroup, icons};
use crate::theme;
use crate::zoom::px;

pub(crate) struct RunCard {
    pub title: String,
    pub detail: String,
    pub state: &'static str,
    pub time: String,
    pub provider: Option<ProviderGroup>,
}

impl RunCard {
    pub fn of(p: &ProjectState, d: &DaemonState, key: &ThreadKey) -> Option<Self> {
        let r = p.run(key.run)?;
        let lease = r.latest().and_then(|l| p.lease(l));
        let provider = lease.and_then(|l| {
            Some(ProviderGroup::for_model(
                &l.grant.model,
                &d.harness(l.grant.harness)?.kind,
            ))
        });
        let state = match (r.is_open(), lease) {
            (false, _) => "Finished",
            (true, _) if super::subagents::active(p, key, None) => "Running",
            (true, Some(_)) => "Idle",
            (true, None) => "Queued",
        };
        let until = r.closed.unwrap_or_else(crate::words::now);
        Some(Self {
            title: p.name_of(key.agent),
            detail: String::new(),
            state,
            time: crate::words::duration(until.since(r.opened)),
            provider,
        })
    }

    pub fn dated(p: &ProjectState, d: &DaemonState, key: &ThreadKey) -> Option<Self> {
        let opened = p.run(key.run)?.opened;
        Some(Self {
            time: crate::words::when(opened, crate::words::now(), &crate::words::local_zone()),
            ..Self::of(p, d, key)?
        })
    }

    pub fn draw(self, id: &str, cx: &gpui::App) -> gpui::Div {
        let icon = self
            .provider
            .map(|p| crate::chat::model_picker::provider_icon(&p, 21.))
            .unwrap_or_else(|| icons::drawn(icons::BRAIN, 21.).into_any_element());
        div()
            .w_full()
            .py(px(8.))
            .px(px(6.))
            .flex()
            .items_center()
            .gap(px(9.))
            .text_size(px(theme::SMALL))
            .text_color(theme::muted())
            .child(
                div().relative().flex_none().child(icon).child(
                    div()
                        .absolute()
                        .right(px(-2.))
                        .bottom(px(-2.))
                        .size(px(9.))
                        .rounded_full()
                        .bg(if self.state == "Running" {
                            theme::link()
                        } else {
                            theme::dim()
                        }),
                ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .overflow_hidden()
                            .text_color(theme::text())
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.title),
                    )
                    .when(!self.detail.is_empty(), |d| {
                        d.child(
                            div()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .overflow_hidden()
                                .child(shine(
                                    format!("shine-{id}"),
                                    self.detail,
                                    self.state == "Running",
                                    cx,
                                )),
                        )
                    }),
            )
            .when(self.state != "Running", |d| d.child(self.state))
            .child(self.time)
    }
}
