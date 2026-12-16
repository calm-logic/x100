use super::ThreadPane;
use crate::{chat::icons, notice, theme, widgets, zoom::px};
use gpui::{AnyElement, Context, SharedString, div, prelude::*};
use x100_core::{
    event::Seq,
    fold::ChatItem,
    message::{ChatTarget, ConversationEdit, ForkPoint},
};
use x100_proto::EditConversation;

impl ThreadPane {
    pub(super) fn fork(
        &self,
        i: usize,
        key: &str,
        after: Seq,
        narration: Option<String>,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let target = *self.chat.as_ref()?.conversation.read(cx);
        if target == ChatTarget::New {
            return None;
        }
        let project = self.project;
        let through = if let Some(id) = key.strip_prefix("message:").and_then(|s| s.parse().ok()) {
            self.session.read(cx).project(project, |p, _| {
                p.chat()
                    .iter()
                    .find(|e| matches!(e.item, ChatItem::Message(m) if m == id))
                    .map(|e| e.seq)
            })??
        } else {
            key.strip_prefix("report:")
                .and_then(|s| s.parse().ok())
                .map(Seq)
                .unwrap_or(after)
        };
        let edit = ConversationEdit::Fork(ForkPoint {
            source: target,
            through,
            key: key.into(),
            narration,
        });
        let symbol = r#"<circle cx="6" cy="5" r="2.5"/><circle cx="18" cy="5" r="2.5"/><circle cx="6" cy="19" r="2.5"/><path d="M6 8v8M18 8q0 5-6 5t-6 3"/>"#;
        let button = widgets::icon_button(
            SharedString::from(format!("fork-{i}")),
            "Fork thread here",
            false,
        )
        .debug_selector(move || format!("fork-{i}"))
        .size(px(18.))
        .child(icons::drawn(symbol, 14.));
        Some(
            button
                .on_click(cx.listener(move |this, _, _, cx| {
                    if matches!(this.forking, Some(notice::Outcome::Working)) {
                        return;
                    }
                    let client = this.session.read(cx).client().clone();
                    let request = EditConversation {
                        project,
                        target,
                        edit: edit.clone(),
                    };
                    this.forking = Some(notice::Outcome::Working);
                    cx.notify();
                    notice::run(
                        cx,
                        async move { client.request(request).await },
                        move |pane, result, cx| {
                            match result {
                                Ok(reply) => {
                                    pane.forking = None;
                                    pane.session.update(cx, |s, cx| {
                                        if s.selected() == Some(project)
                                            && s.conversation(project) == target
                                        {
                                            s.turn_to(project, reply.target, cx)
                                        }
                                    });
                                }
                                Err(reason) => pane.forking = Some(reason),
                            }
                            cx.notify();
                        },
                    );
                }))
                .into_any_element(),
        )
    }

    pub(super) fn fork_link(&self, key: &str, cx: &Context<Self>) -> Option<AnyElement> {
        let target = *self.chat.as_ref()?.conversation.read(cx);
        let ChatTarget::Thread(root) = target else {
            return None;
        };
        if key != format!("message:{root}") {
            return None;
        }
        let project = self.project;
        let (point, title) = self.session.read(cx).project(project, |p, _| {
            let point = p.fork_point(target)?.clone();
            let title = p
                .conversations()
                .into_iter()
                .find(|c| c.target == point.source)
                .map(|c| c.title);
            Some((point, title))
        })??;
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .p(px(10.))
                .text_size(px(theme::SMALL))
                .text_color(theme::muted())
                .child("Forked from")
                .when(title.is_none(), |d| d.child("a removed thread"))
                .when_some(title, |d, title| {
                    d.child(
                        widgets::reachable(widgets::clickable("fork-origin"))
                            .debug_selector(|| "fork-origin".into())
                            .text_color(theme::link())
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(title)
                            .on_click(cx.listener(move |pane, _, _, cx| {
                                pane.session.update(cx, |s, cx| {
                                    s.jump_to(project, point.source, point.key.clone(), cx)
                                });
                            })),
                    )
                })
                .into_any_element(),
        )
    }
}
