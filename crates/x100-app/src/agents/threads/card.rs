use gpui::{AnyElement, Context, FontWeight, div, prelude::*};
use x100_client::waiting::{self, Go};
use x100_client::words;
use x100_core::fold::{Act, Waiting};
use x100_core::need::Need;

use super::ThreadPane;
use crate::notice::{self, Outcome};
use crate::zoom::px;
use crate::{glass, select, theme, widgets};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardShown {
    pub key: String,
    pub waiting: Waiting,
    pub label: &'static str,
    pub when: String,
    pub title: String,
    pub detail: Option<String>,
    pub acts: Vec<Act>,
    pub settled: Option<String>,
}

impl CardShown {
    pub fn selector(&self) -> String {
        format!("card-{}", self.key)
    }

    pub fn button(&self, act: Act) -> String {
        let slug = waiting::act(act).to_lowercase().replace(' ', "-");
        format!("card-{}-{slug}", self.key)
    }
}

impl gpui::EventEmitter<Go> for ThreadPane {}

impl ThreadPane {
    pub(super) fn card_shown(&self, key: &str, need: &Need, cx: &gpui::App) -> Option<CardShown> {
        let w = &need.waiting;
        self.session
            .read(cx)
            .project(self.project, |p, d| CardShown {
                key: key.to_owned(),
                waiting: w.clone(),
                label: waiting::label(w),
                when: words::when(w.since, words::now(), &words::local_zone()),
                title: waiting::title(Some(p), d, w),
                detail: waiting::detail(Some(p), d, w),
                acts: if need.is_open() {
                    w.acts().to_vec()
                } else {
                    Vec::new()
                },
                settled: need.settled.as_ref().map(|s| waiting::settled(p, d, s)),
            })
    }

    pub fn cards(&self, cx: &gpui::App) -> Vec<CardShown> {
        self.drawn
            .iter()
            .filter_map(|d| match &d.shown.item {
                x100_client::thread_view::Item::Need(need) => {
                    self.card_shown(&d.shown.key, need, cx)
                }
                _ => None,
            })
            .collect()
    }

    fn act(&mut self, card: &CardShown, act: Act, cx: &mut Context<Self>) {
        if let Some(go) = waiting::go(&card.waiting, act) {
            cx.emit(go);
            return;
        }
        if self.pressing.get(&card.key) == Some(&Outcome::Working) {
            return;
        }
        let (key, w, project) = (card.key.clone(), card.waiting.clone(), self.project);
        self.pressing.insert(key.clone(), Outcome::Working);
        cx.notify();
        let client = self.session.read(cx).client().clone();
        notice::run(
            cx,
            async move { waiting::press(&client, project, &w, act).await },
            move |this, result, cx| {
                match result {
                    Ok(_) => this.pressing.remove(&key),
                    Err(outcome) => this.pressing.insert(key, outcome),
                };
                cx.notify();
            },
        );
    }

    pub(super) fn card(&mut self, key: &str, need: &Need, cx: &mut Context<Self>) -> AnyElement {
        let Some(card) = self.card_shown(key, need, cx) else {
            return div().into_any_element();
        };
        let outcome = self.pressing.get(key).filter(|_| card.settled.is_none());
        let busy = outcome == Some(&Outcome::Working);
        let open = card.settled.is_none();
        let buttons: Vec<AnyElement> = card
            .acts
            .iter()
            .enumerate()
            .map(|(n, act)| self.button(&card, *act, n == 0, busy, cx))
            .collect();
        let selector = card.selector();
        let state = outcome.map(|o| {
            let selector = format!("{selector}-{}", if busy { "working" } else { "error" });
            notice::line(o).debug_selector(move || selector.clone())
        });
        let settled = card.settled.clone().map(|words| {
            let selector = format!("{selector}-settled");
            div()
                .debug_selector(move || selector.clone())
                .text_size(px(theme::SMALL))
                .text_color(theme::muted())
                .child(select::text(words))
        });
        div()
            .w_full()
            .py(px(4.))
            .child(
                div()
                    .debug_selector(move || selector.clone())
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .px(px(14.))
                    .py(px(10.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(if open { theme::ask() } else { theme::line() })
                    .bg(theme::raised())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(px(theme::TINY))
                            .child(
                                div()
                                    .text_color(if open { theme::ask() } else { theme::dim() })
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(select::label(card.label.to_uppercase())),
                            )
                            .child(
                                div()
                                    .text_color(theme::dim())
                                    .child(select::label(card.when)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(theme::TEXT))
                            .text_color(if open { theme::text() } else { theme::muted() })
                            .child(select::text(card.title)),
                    )
                    .children(card.detail.map(detail))
                    .children(settled)
                    .when(!buttons.is_empty() || state.is_some(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(8.))
                                .children(buttons)
                                .children(state),
                        )
                    }),
            )
            .into_any_element()
    }

    fn button(
        &self,
        card: &CardShown,
        act: Act,
        first: bool,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = card.button(act);
        let label = waiting::act(act);
        let sends = waiting::go(&card.waiting, act).is_none();
        if busy && sends {
            let selector = format!("{id}-off");
            return div()
                .debug_selector(move || selector.clone())
                .flex_none()
                .px(px(10.))
                .py(px(5.))
                .text_size(px(theme::SMALL))
                .text_color(theme::muted())
                .opacity(0.4)
                .child(label)
                .into_any_element();
        }
        let (pane, shown) = (cx.entity().downgrade(), card.clone());
        let press = move |_: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut gpui::App| {
            let _ = pane.update(cx, |this, cx| this.act(&shown, act, cx));
        };
        if first {
            return glass::primary(gpui::SharedString::from(id.clone()), label)
                .selector(id)
                .on_click(press)
                .into_any_element();
        }
        let selector = id.clone();
        widgets::button(gpui::SharedString::from(id), label)
            .debug_selector(move || selector.clone())
            .on_click(press)
            .into_any_element()
    }
}

fn detail(text: String) -> impl IntoElement {
    div()
        .px(px(10.))
        .py(px(6.))
        .rounded(px(8.))
        .bg(theme::theirs())
        .font_family(theme::MONO)
        .text_size(px(theme::TINY))
        .text_color(theme::muted())
        .children(
            text.lines()
                .map(|l| div().child(select::text(l.to_owned())))
                .collect::<Vec<_>>(),
        )
}
