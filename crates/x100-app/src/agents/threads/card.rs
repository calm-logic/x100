use gpui::{AnyElement, Context, FontWeight, div, prelude::*};
use x100_client::waiting::{self, Go};
use x100_client::words;
use x100_core::fold::{Act, Waiting, WaitingKind};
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
    pub acknowledged: bool,
    pub needs_attention: bool,
}

fn action_label(act: Act) -> &'static str {
    match act {
        Act::RaiseBudget => "View usage",
        _ => waiting::act(act),
    }
}

impl CardShown {
    pub fn selector(&self) -> String {
        format!("card-{}", self.key)
    }

    pub fn button(&self, act: Act) -> String {
        let slug = action_label(act).to_lowercase().replace(' ', "-");
        format!("card-{}-{slug}", self.key)
    }
}

impl gpui::EventEmitter<Go> for ThreadPane {}

impl ThreadPane {
    pub(super) fn card_shown(&self, key: &str, need: &Need, cx: &gpui::App) -> Option<CardShown> {
        let w = &need.waiting;
        let session = self.session.read(cx);
        session.project(self.project, |p, d| {
            let current = need.is_open()
                && (w.kind.harness_occurrence().is_none()
                    || d.waiting([p]).iter().any(|active| active.kind == w.kind));
            let attention = session
                .acknowledgements
                .needs_attention(self.project, &w.kind);
            CardShown {
                key: key.to_owned(),
                waiting: w.clone(),
                label: waiting::label(w),
                when: words::when(w.since, words::now(), &words::local_zone()),
                title: match w.kind {
                    WaitingKind::Budget { .. } => {
                        "New turns are paused until you raise the project spending limit.".into()
                    }
                    _ => waiting::title(Some(p), d, w),
                },
                detail: waiting::detail(Some(p), d, w),
                acts: if current {
                    w.acts().to_vec()
                } else {
                    Vec::new()
                },
                settled: need.settled.as_ref().map(|s| waiting::settled(p, d, s)),
                acknowledged: current && !attention,
                needs_attention: current && attention,
            }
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
        let needs_attention = card.needs_attention;
        let harness = matches!(card.waiting.kind, WaitingKind::Harness { .. });
        let acknowledge = (harness && needs_attention).then(|| self.acknowledge_button(&card, cx));
        let mut buttons: Vec<AnyElement> = card
            .acts
            .iter()
            .enumerate()
            .map(|(n, act)| self.button(&card, *act, n == 0, busy, cx))
            .collect();
        if let WaitingKind::Stuck {
            why: x100_core::fold::Stuck::GaveUp { task, .. },
            ..
        } = card.waiting.kind
        {
            let id = format!("{}-open-task", card.selector());
            buttons.insert(
                0,
                widgets::reachable(widgets::clickable(id.clone()))
                    .debug_selector(move || id.clone())
                    .px(px(8.))
                    .py(px(4.))
                    .text_color(theme::link())
                    .child("Open task")
                    .on_click(
                        cx.listener(move |_, _, _, cx| cx.emit(crate::tabs::Open::Task(task))),
                    )
                    .into_any_element(),
            );
        }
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
                    .border_color(if needs_attention {
                        theme::ask()
                    } else {
                        theme::line()
                    })
                    .bg(theme::raised())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(px(theme::TINY))
                            .child(
                                div()
                                    .text_color(if needs_attention {
                                        theme::ask()
                                    } else {
                                        theme::dim()
                                    })
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(select::label(card.label.to_uppercase())),
                            )
                            .child(
                                div()
                                    .text_color(theme::dim())
                                    .child(select::label(card.when)),
                            )
                            .child(div().flex_1())
                            .when(open && card.acknowledged, |d| {
                                d.child(div().text_color(theme::muted()).child("Acknowledged"))
                            })
                            .children(acknowledge),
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

    fn acknowledge_button(
        &self,
        card: &CardShown,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let selector = format!("{}-acknowledge", card.selector());
        let (key, need) = (card.key.clone(), card.waiting.kind.clone());
        let occurrence = need.harness_occurrence().expect("a harness alert");
        widgets::icon_button(
            gpui::SharedString::from(format!("{selector}-{}", occurrence.0)),
            "Acknowledge alert",
            false,
        )
        .debug_selector(move || selector.clone())
        .bg(theme::selected())
        .text_size(px(theme::TEXT))
        .child("✓")
        .on_click(cx.listener(move |this, _, _, cx| {
            let result = this.session.update(cx, |session, cx| {
                session.acknowledge(this.project, &need, cx)
            });
            match result {
                Ok(()) => {
                    this.pressing.remove(&key);
                }
                Err(error) => {
                    this.pressing.insert(
                        key.clone(),
                        Outcome::Failed(format!("Could not remember the acknowledgement: {error}")),
                    );
                }
            }
            cx.notify();
        }))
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
        let label = action_label(act);
        let sends = waiting::go(&card.waiting, act).is_none();
        if busy && sends {
            let selector = format!("{id}-off");
            return div()
                .debug_selector(move || selector.clone())
                .flex_none()
                .px(px(10.))
                .py(px(5.))
                .text_size(px(theme::SMALL))
                .text_color(theme::dim())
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
