use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use crate::zoom::px;
use gpui::{
    AnyElement, Context, Entity, FontWeight, KeyDownEvent, ScrollHandle, Subscription, WeakEntity,
    Window, div, prelude::*,
};
use x100_client::questions::Card;
use x100_client::stack::{self, Approval, Body, Item};
use x100_client::{Change, ClientError};
use x100_core::action::{Decision, Risk};
use x100_core::fold::{Act, Key, ProjectPart};
use x100_core::id::{ActionId, MessageId, ProjectId};
use x100_proto::ErrorCode;

use crate::chat::Composer;
use crate::notice::{self, Outcome};
use crate::session::{Session, SessionEvent};
use crate::tabs::MainPanel;
use crate::{glass, select, theme, widgets, words};

pub const SHARE: f32 = 0.4;
pub(crate) const SHORT_SHARE: f32 = 0.52;
pub fn alt_key(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("\u{2325}{key}")
    } else {
        format!("Alt+{key}")
    }
}

fn tip(text: String) -> impl Fn(&mut Window, &mut gpui::App) -> gpui::AnyView + 'static {
    move |_, cx| cx.new(|_| widgets::HoverTip(text.clone().into())).into()
}

pub const DECIDE_AFTER: Duration = Duration::from_secs(1);

pub struct Dock {
    session: Entity<Session>,
    project: ProjectId,
    composer: Entity<Composer>,
    main: WeakEntity<MainPanel>,
    items: Vec<Item>,
    shown: Option<Key>,
    appeared: Option<Instant>,
    folded: HashSet<Key>,
    outcomes: HashMap<ActionId, Outcome>,
    scroll: ScrollHandle,
    scrolled_actions: Option<usize>,
    _subscription: Subscription,
}

impl Dock {
    pub fn new(
        session: Entity<Session>,
        project: ProjectId,
        composer: Entity<Composer>,
        main: WeakEntity<MainPanel>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| match event {
            SessionEvent::Changed(Change::Project {
                project, changes, ..
            }) if *project == this.project => {
                let ours = [
                    ProjectPart::HeldActions,
                    ProjectPart::Chat,
                    ProjectPart::Tasks,
                    ProjectPart::Team,
                    ProjectPart::Looks,
                ];
                if ours.iter().any(|p| changes.parts.contains(p)) {
                    this.refresh(cx);
                }
            }
            SessionEvent::Changed(Change::Reset) => this.refresh(cx),
            SessionEvent::Stack(project, key) if *project == this.project => {
                this.refresh(cx);
                this.folded.remove(key);
                this.select(*key, cx);
            }
            _ => {}
        });
        let mut dock = Self {
            session,
            project,
            composer,
            main,
            items: Vec::new(),
            shown: None,
            appeared: None,
            folded: HashSet::new(),
            outcomes: HashMap::new(),
            scroll: ScrollHandle::new(),
            scrolled_actions: None,
            _subscription: subscription,
        };
        dock.refresh(cx);
        dock
    }

    pub fn shown_question(&self) -> Option<&Card> {
        stack::shown(&self.items, self.shown).and_then(Item::question)
    }

    pub fn next_question(&self) -> Option<MessageId> {
        let first = || self.items.iter().find_map(Item::question);
        self.shown_question().or_else(first).map(|card| card.id)
    }

    pub fn answering(&self, question: MessageId) -> Option<String> {
        let key = Key::Question(question);
        let at = stack::position(&self.items, Some(key))?;
        let (item, count) = (&self.items[at], self.items.len());
        let card = item.question()?;
        let which = if count > 1 {
            format!("{} of {count}", at + 1)
        } else {
            "the card".into()
        };
        let in_view = self.shown == Some(key) && !self.folded.contains(&key);
        Some(if in_view {
            format!("Answering {which} above")
        } else {
            format!("Answering {which}: {}", card.body)
        })
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let items = self
            .session
            .read(cx)
            .project(self.project, stack::items)
            .unwrap_or_default();
        let before: Vec<Key> = self.items.iter().map(|i| i.key).collect();
        let shown = stack::settle(&items, self.shown, &before);
        let changed = items != self.items || shown != self.shown;
        if shown != self.shown {
            self.appeared = Some(cx.background_executor().now());
            self.scroll.set_offset(gpui::point(px(0.), px(0.)));
        }
        self.shown = shown;
        self.outcomes.retain(|id, _| {
            items
                .iter()
                .any(|i| i.approval().is_some_and(|a| a.action == *id))
        });
        self.folded
            .retain(|key| items.iter().any(|i| i.key == *key));
        self.items = items;
        if changed {
            cx.notify();
        }
    }

    fn show(&mut self, key: Key, cx: &mut Context<Self>) {
        if self.shown == Some(key) || !self.items.iter().any(|i| i.key == key) {
            return;
        }
        self.shown = Some(key);
        self.appeared = Some(cx.background_executor().now());
        self.scroll.set_offset(gpui::point(px(0.), px(0.)));
        cx.notify();
    }

    fn select(&mut self, key: Key, cx: &mut Context<Self>) {
        self.show(key, cx);
        if let Key::Question(question) = key {
            self.composer.update(cx, |c, cx| c.answer(question, cx));
        }
        cx.notify();
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(key) = stack::step(&self.items, self.shown, by) {
            self.select(key, cx);
        }
    }

    fn shown_approval(&self) -> Option<&Approval> {
        stack::shown(&self.items, self.shown).and_then(Item::approval)
    }

    pub fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let m = e.keystroke.modifiers;
        if !m.alt || m.control || m.platform || m.shift || self.items.is_empty() {
            return false;
        }
        match e.keystroke.key.as_str() {
            "down" => self.step(1, cx),
            "up" => self.step(-1, cx),
            "y" => self.decide_by_key(Decision::Approved, window, cx),
            "n" => self.decide_by_key(Decision::Denied, window, cx),
            _ => return false,
        }
        true
    }

    fn decide_by_key(&mut self, decision: Decision, window: &mut Window, cx: &mut Context<Self>) {
        let seen = self
            .appeared
            .is_some_and(|at| cx.background_executor().now().duration_since(at) >= DECIDE_AFTER);
        let Some(action) = self.shown_approval().map(|a| a.action) else {
            return;
        };
        let folded = self.shown.is_some_and(|key| self.folded.contains(&key));
        let controls_visible = self.scrolled_actions.is_none_or(|index| {
            let viewport = self.scroll.bounds();
            let offset = self.scroll.offset().y;
            self.scroll.bounds_for_item(index).is_some_and(|b| {
                b.top() + offset >= viewport.top() && b.bottom() + offset <= viewport.bottom()
            })
        });
        if seen && !folded && controls_visible {
            self.decide(action, decision, window, cx);
        }
    }

    fn decide(
        &mut self,
        action: ActionId,
        decision: Decision,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_composer(window, cx);
        if matches!(self.outcomes.get(&action), Some(Outcome::Working)) {
            return;
        }
        self.outcomes.insert(action, Outcome::Working);
        cx.notify();
        let client = self.session.read(cx).client().clone();
        let project = self.project;
        cx.spawn(async move |this, cx| {
            let result = client.decide_action(project, action, decision).await;
            let _ = this.update(cx, |this, cx| this.decided(action, result, cx));
        })
        .detach();
    }

    pub fn decided(
        &mut self,
        action: ActionId,
        result: Result<(), ClientError>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(()) => {}
            Err(ClientError::Rpc(e)) if e.code == ErrorCode::WrongState => {
                self.outcomes.remove(&action);
            }
            Err(e) => {
                self.outcomes.insert(action, Outcome::of(&e));
                if self.shown_approval().is_some_and(|a| a.action == action) {
                    self.scroll.scroll_to_bottom();
                }
            }
        }
        cx.notify();
    }

    fn focus_composer(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.update(cx, |c, cx| c.focus(window, cx));
    }

    fn open(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        go: impl FnOnce(&mut MainPanel, &mut Context<MainPanel>),
    ) {
        self.focus_composer(window, cx);
        if let Some(main) = self.main.upgrade() {
            main.update(cx, go);
        }
    }
}

fn kind_selector(item: &Item) -> &'static str {
    match &item.body {
        Body::Approval(a) if a.merge => "dock-kind-merge",
        Body::Approval(_) => "dock-kind-approval",
        Body::Question(_) => "dock-kind-question",
    }
}

fn off(id: String, label: &'static str) -> impl IntoElement {
    let selector = id.clone();
    div()
        .id(gpui::SharedString::from(id))
        .debug_selector(move || selector.clone())
        .flex_none()
        .px(px(10.))
        .py(px(5.))
        .rounded_full()
        .text_size(px(theme::SMALL))
        .text_color(theme::muted())
        .opacity(0.4)
        .child(label)
}

impl Dock {
    fn arrows(&self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let (first, last) = (at == 0, at + 1 == self.items.len());
        let arrow = |id: &'static str,
                     symbol: &'static str,
                     ends: bool,
                     by: isize,
                     hint: String,
                     cx: &mut Context<Self>| {
            if ends {
                return off(format!("{id}-off"), symbol).into_any_element();
            }
            widgets::round_button(id, symbol)
                .debug_selector(move || id.to_owned())
                .tooltip(tip(hint))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.focus_composer(window, cx);
                    this.step(by, cx);
                }))
                .into_any_element()
        };
        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(arrow(
                "dock-prev",
                "\u{2039}",
                first,
                -1,
                format!("Previous ({})", alt_key("\u{2191}")),
                cx,
            ))
            .child(arrow(
                "dock-next",
                "\u{203a}",
                last,
                1,
                format!("Next ({})", alt_key("\u{2193}")),
                cx,
            ))
            .into_any_element()
    }

    fn header(&self, item: &Item, at: usize, folded: bool, cx: &mut Context<Self>) -> AnyElement {
        let key = item.key;
        let (n, m) = (at + 1, self.items.len());
        let kind = kind_selector(item);
        div()
            .id("dock-header")
            .debug_selector(|| "dock-header".into())
            .flex_none()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(8.))
            .child(
                widgets::icon_button(
                    "dock-fold",
                    if folded { "Expand" } else { "Collapse" },
                    false,
                )
                .debug_selector(|| "dock-fold".into())
                .child(if folded { "\u{25b8}" } else { "\u{25be}" })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.focus_composer(window, cx);
                    if !this.folded.remove(&key) {
                        this.folded.insert(key);
                    }
                    cx.notify();
                })),
            )
            .child(
                div()
                    .debug_selector(move || kind.into())
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(item.heading().to_owned()),
            )
            .child(
                div()
                    .debug_selector(move || format!("dock-at-{n}-of-{m}"))
                    .text_color(theme::muted())
                    .child(format!("{n} of {m}")),
            )
            .child(div().ml_auto().child(self.arrows(at, cx)))
            .into_any_element()
    }

    fn folded_line(item: &Item) -> String {
        match &item.body {
            Body::Approval(a) => format!("{} wants to {}", a.name, a.what),
            Body::Question(card) => card.body.clone(),
        }
    }

    fn approval_body(&self, item: &Item, a: &Approval, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let zone = words::local_zone();
        let when = words::when(item.since, words::now(), &zone);
        let link = |id: &'static str, text: String| {
            widgets::clickable(id)
                .debug_selector(move || id.to_owned())
                .text_color(theme::link())
                .child(text)
        };
        let mut meta = div()
            .flex_none()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .text_size(px(theme::TINY))
            .text_color(theme::muted());
        if let Some((task, title)) = a.task.clone() {
            meta = meta.child(link("dock-task", title).on_click(cx.listener(
                move |this, _, window, cx| {
                    this.open(window, cx, move |m, cx| m.open_task(task, cx))
                },
            )));
        }
        if let Some(run) = a.run.clone() {
            meta = meta.child(
                link("dock-thread", format!("{}\u{2019}s thread", a.name)).on_click(cx.listener(
                    move |this, _, window, cx| {
                        let run = run.clone();
                        this.open(window, cx, move |m, cx| m.open_run(run, cx))
                    },
                )),
            );
        }
        meta = meta.child(div().debug_selector(|| "dock-time".into()).child(when));
        let mut parts = vec![
            div()
                .debug_selector(|| "dock-approval-request".into())
                .flex_none()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(theme::TEXT))
                .child(select::text(format!("{} wants to {}", a.name, a.what)))
                .into_any_element(),
            meta.into_any_element(),
        ];
        if !a.details.is_empty() {
            parts.push(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .p(px(8.))
                    .rounded(px(6.))
                    .bg(theme::bg())
                    .font_family(theme::MONO)
                    .text_size(px(theme::SMALL))
                    .text_color(theme::body())
                    .children(a.details.iter().enumerate().map(|(i, line)| {
                        div()
                            .debug_selector(move || format!("dock-detail-{i}"))
                            .min_h(px(theme::SMALL + 3.))
                            .child(select::text(line.clone()))
                    }))
                    .into_any_element(),
            );
        }
        let flagged = match a.risk {
            Some(risk) => format!("{} \u{b7} {}", words::risk(risk), a.kind),
            None => "Flagged".into(),
        };
        parts.push(
            div()
                .flex_none()
                .text_size(px(theme::TINY))
                .text_color(if a.risk == Some(Risk::High) {
                    theme::error()
                } else {
                    theme::ask()
                })
                .child(select::text(flagged))
                .into_any_element(),
        );
        if !a.why.is_empty() {
            parts.push(
                div()
                    .flex_none()
                    .text_size(px(theme::SMALL))
                    .text_color(theme::muted())
                    .child(select::text(a.why.clone()))
                    .into_any_element(),
            );
        }
        parts
    }

    fn question_body(&self, card: &Card, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let id = card.id;
        let mut parts = vec![select::text(card.body.clone()).into_any_element()];
        for (i, option) in card.options.iter().enumerate() {
            parts.push(
                div()
                    .id(("question-option", i))
                    .debug_selector(move || format!("question-option-{}", i + 1))
                    .flex_none()
                    .cursor_pointer()
                    .p(px(6.))
                    .rounded(px(6.))
                    .hover(|d| d.bg(theme::hover()))
                    .child(format!(
                        "\u{25cb} {}. {}{}",
                        i + 1,
                        option.label,
                        if option.recommended {
                            " (Recommended)"
                        } else {
                            ""
                        }
                    ))
                    .child(
                        div()
                            .text_color(theme::muted())
                            .child(option.description.clone()),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.composer.update(cx, |c, cx| {
                            c.choose(id, i + 1, cx);
                            c.focus(window, cx);
                        });
                    }))
                    .into_any_element(),
            );
        }
        parts
    }

    fn actions(&self, item: &Item, a: &Approval, cx: &mut Context<Self>) -> AnyElement {
        let action = a.action;
        let busy = matches!(self.outcomes.get(&action), Some(Outcome::Working));
        let mut row = div()
            .id("dock-actions")
            .debug_selector(|| "dock-actions".into())
            .flex_none()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(8.));
        for act in item.acts {
            row = match act {
                Act::Review => {
                    let task = a.task.as_ref().map(|(t, _)| *t);
                    row.child(
                        widgets::button("dock-review", "Review")
                            .debug_selector(|| "dock-review".into())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(task) = task {
                                    this.open(window, cx, move |m, cx| m.review(task, cx));
                                }
                            })),
                    )
                }
                Act::Approve if busy => row.child(off("dock-approve-off".into(), "Approve")),
                Act::Approve => row.child(
                    div()
                        .id("dock-approve-tip")
                        .tooltip(tip(format!("Approve ({})", alt_key("Y"))))
                        .child(
                            glass::primary("dock-approve", "Approve")
                                .selector("dock-approve")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.decide(action, Decision::Approved, window, cx)
                                })),
                        ),
                ),
                Act::Deny | Act::SendBack if busy => row.child(off(
                    "dock-deny-off".into(),
                    if a.merge { "Send back" } else { "Deny" },
                )),
                Act::Deny | Act::SendBack => {
                    let word = if a.merge { "Send back" } else { "Deny" };
                    row.child(
                        widgets::button("dock-deny", word)
                            .debug_selector(|| "dock-deny".into())
                            .tooltip(tip(format!("{word} ({})", alt_key("N"))))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.decide(action, Decision::Denied, window, cx)
                            })),
                    )
                }
                _ => row,
            };
        }
        row.into_any_element()
    }
}

impl Render for Dock {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.scrolled_actions = None;
        let Some(at) = stack::position(&self.items, self.shown) else {
            return div().into_any_element();
        };
        let item = self.items[at].clone();
        let folded = self.folded.contains(&item.key);
        let short = crate::chat::short_chat(window);
        let id = match &item.body {
            Body::Approval(a) => a.action.to_string(),
            Body::Question(card) => card.id.to_string(),
        };
        let mut parts = match &item.body {
            Body::Approval(a) => self.approval_body(&item, a, cx),
            Body::Question(card) => self.question_body(card, cx),
        };
        let mut card = div()
            .id("dock")
            .debug_selector(|| "dock".into())
            .relative()
            .min_h_0()
            .flex()
            .flex_col()
            .rounded(px(12.))
            .bg(theme::raised())
            .child(self.header(&item, at, folded, cx));
        if folded {
            card = card.child(
                div()
                    .flex_none()
                    .px(px(12.))
                    .pb(px(8.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(theme::muted())
                    .child(Self::folded_line(&item)),
            );
        } else {
            let mut actions = item.approval().map(|approval| {
                if let Some(outcome) = self.outcomes.get(&approval.action) {
                    let selector = if matches!(outcome, Outcome::Working) {
                        "dock-working"
                    } else {
                        "dock-error"
                    };
                    parts.push(
                        notice::line(outcome)
                            .debug_selector(move || selector.into())
                            .flex_none()
                            .into_any_element(),
                    );
                }
                self.actions(&item, approval, cx)
            });
            if short && let Some(controls) = actions.take() {
                self.scrolled_actions = Some(parts.len());
                parts.push(controls);
            }
            card = card.child(
                div()
                    .id("dock-body")
                    .debug_selector(|| "dock-body".into())
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .px(px(12.))
                    .pb(px(6.))
                    .children(parts),
            );
            card = card.children(actions);
        }
        div()
            .debug_selector(move || format!("dock-item-{id}"))
            .w_full()
            .flex_none()
            .max_h(gpui::relative(if short { SHORT_SHARE } else { SHARE }))
            .flex()
            .flex_col()
            .px(px(14.))
            .pt(px(if short { 4. } else { 12. }))
            .child(card)
            .into_any_element()
    }
}
