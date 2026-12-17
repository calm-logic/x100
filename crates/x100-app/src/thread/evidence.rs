use gpui::{AnyElement, ClickEvent, Context, div, prelude::*};
use x100_client::roadmap::AttachedEvidence;

use super::ThreadView;
use crate::chat::icons;
use crate::zoom::px;
use crate::{files, select, theme, widgets};

fn quiet(text: String) -> gpui::Div {
    div()
        .text_size(px(theme::TINY))
        .text_color(theme::muted())
        .child(select::text(text))
}

impl ThreadView {
    pub(super) fn attached(
        &self,
        i: usize,
        ev: &AttachedEvidence,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (session, project) = (&self.session, self.project);
        let media = ev.file.as_ref().and_then(|f| {
            if f.media_type.starts_with("video/") {
                return Some(files::video_tile(
                    session,
                    project,
                    f.id,
                    &f.name,
                    &f.media_type,
                ));
            }
            if f.media_type == "image/gif" {
                return Some(files::recording(
                    session,
                    project,
                    f.id,
                    &f.media_type,
                    px(180.),
                    cx,
                ));
            }
            files::inline_image(session, project, f.id, &f.media_type, px(160.), cx)
        });
        self.evidence(i, ev, media, cx)
    }

    pub(super) fn evidence(
        &self,
        i: usize,
        ev: &AttachedEvidence,
        media: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = ev.id;
        let is_open = self.evidence_open.contains(&id);
        let detail = ev.detail.clone().filter(|_| is_open || media.is_none());
        let facts = [
            Some(format!("{} \u{b7} {}", ev.kind, ev.environment)),
            ev.file
                .as_ref()
                .map(|f| format!("{} \u{b7} {}", f.name, f.media_type)),
        ];
        let more = widgets::icon_button(format!("evidence-more-{id}"), "Details", is_open);
        let more = widgets::reachable(more)
            .debug_selector(|| "evidence-more".into())
            .child(icons::drawn(icons::MORE, 14.))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if !this.evidence_open.remove(&id) {
                    this.evidence_open.insert(id);
                }
                this.list.splice(i..i + 1, 1);
                cx.notify();
            }));
        let summary = div()
            .flex_1()
            .min_w_0()
            .text_size(px(theme::SMALL))
            .text_color(theme::text())
            .child(select::text(ev.summary.clone()));
        div()
            .debug_selector(|| "comment-evidence".into())
            .flex()
            .flex_col()
            .gap(px(4.))
            .p(px(8.))
            .rounded(px(8.))
            .bg(theme::bg())
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(6.))
                    .child(summary)
                    .child(more),
            )
            .when(is_open, |d| {
                d.child(
                    div()
                        .debug_selector(|| "evidence-details".into())
                        .children(facts.into_iter().flatten().map(quiet)),
                )
            })
            .children(detail.map(|detail| {
                quiet(detail)
                    .px(px(6.))
                    .py(px(3.))
                    .rounded(px(5.))
                    .bg(gpui::rgb(0x111113))
                    .font_family(theme::MONO)
            }))
            .children(media)
            .into_any_element()
    }
}
