use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use crate::zoom::px;
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FontWeight, KeyDownEvent, ScrollHandle,
    Subscription, WeakEntity, Window, div, prelude::*,
};
use x100_client::questions::Card;
use x100_client::stack::{self, Approval, Body, Item};
use x100_client::{Change, ClientError};
use x100_core::action::{Decision, Risk};
use x100_core::fold::{Act, Key, ProjectPart};
use x100_core::id::{ActionId, MessageId, ProjectId};
use x100_core::message::ChatTarget;
use x100_proto::ErrorCode;

use crate::chat::{Composer, Press};
use crate::notice::{self, Outcome};
use crate::session::{Session, SessionEvent};
use crate::tabs::{MainPanel, Open};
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

pub const DECIDE_AFTER: Duration = Duration::from_secs(1);

pub struct Dock {
    pub(crate) first_send: std::rc::Rc<tokio::sync::Mutex<Option<MessageId>>>,
    session: Entity<Session>,
    project: ProjectId,
    conversation: Entity<ChatTarget>,
    composer: Entity<Composer>,
    main: WeakEntity<MainPanel>,
    items: Vec<Item>,
    shown: Option<Key>,
    appeared: Option<Instant>,
    came_by_itself: bool,
    folded: HashSet<Key>,
    outcomes: HashMap<ActionId, Outcome>,
    scroll: ScrollHandle,
    scrolled_actions: Option<usize>,
    _subscriptions: [Subscription; 2],
}

impl Dock {
    pub fn new(
        session: Entity<Session>,
        project: ProjectId,
        conversation: Entity<ChatTarget>,
        composer: Entity<Composer>,
        main: WeakEntity<MainPanel>,
        cx: &mut Context<Self>,
    ) -> Self {
        let begun = cx.observe(&conversation, |this, _, cx| this.refresh(cx));
        let subscription = cx.subscribe(&session, |this, session, event, cx| match event {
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
            SessionEvent::Selected
                if session.read(cx).selected() == Some(this.project) && this.is_current(cx) =>
            {
                let dock = cx.weak_entity();
                cx.defer(move |cx| {
                    let _ = dock.update(cx, |dock, cx| dock.came_into_view(cx));
                });
            }
            SessionEvent::Stack(project, key)
                if *project == this.project && this.is_current(cx) =>
            {
                this.refresh(cx);
                this.folded.remove(key);
                this.show(*key, cx);
                cx.notify();
            }
            _ => {}
        });
        let mut dock = Self {
            first_send: Default::default(),
            session,
            project,
            conversation,
            composer,
            main,
            items: Vec::new(),
            shown: None,
            appeared: None,
            came_by_itself: false,
            folded: HashSet::new(),
            outcomes: HashMap::new(),
            scroll: ScrollHandle::new(),
            scrolled_actions: None,
            _subscriptions: [subscription, begun],
        };
        dock.refresh(cx);
        dock
    }

    pub(crate) fn conversation(&self) -> &Entity<ChatTarget> {
        &self.conversation
    }

    pub fn shown_question(&self) -> Option<&Card> {
        stack::shown(&self.items, self.shown).and_then(Item::question)
    }

    pub fn next_question(&self) -> Option<&Card> {
        let first = || self.items.iter().find_map(Item::question);
        self.shown_question().or_else(first)
    }

    pub fn place(&self, question: MessageId) -> Option<String> {
        let at = stack::position(&self.items, Some(Key::Question(question)))?;
        let count = self.items.len();
        (count > 1).then(|| format!(" \u{b7} {} of {count}", at + 1))
    }

    pub fn takes_a_digit(&self, cx: &App) -> bool {
        !self.came_by_itself || self.has_settled(cx)
    }

    fn has_settled(&self, cx: &App) -> bool {
        self.appeared
            .is_some_and(|at| cx.background_executor().now().duration_since(at) >= DECIDE_AFTER)
    }

    fn is_current(&self, cx: &App) -> bool {
        self.session.read(cx).conversation(self.project) == *self.conversation.read(cx)
    }

    pub(crate) fn came_into_view(&mut self, cx: &App) {
        self.appeared = Some(cx.background_executor().now());
        self.came_by_itself = true;
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let conversation = *self.conversation.read(cx);
        let items = self
            .session
            .read(cx)
            .project(self.project, |p, d| stack::items_in(p, d, conversation))
            .unwrap_or_default();
        let before: Vec<Key> = self.items.iter().map(|i| i.key).collect();
        let shown = stack::settle(&items, self.shown, &before);
        let changed = items != self.items || shown != self.shown;
        if shown != self.shown {
            self.came_into_view(cx);
            self.scroll = ScrollHandle::new();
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
        self.came_by_itself = false;
        if self.shown == Some(key) || !self.items.iter().any(|i| i.key == key) {
            return;
        }
        self.shown = Some(key);
        self.appeared = Some(cx.background_executor().now());
        self.scroll = ScrollHandle::new();
        cx.notify();
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(key) = stack::step(&self.items, self.shown, by) {
            self.show(key, cx);
        }
    }

    fn shown_approval(&self) -> Option<&Approval> {
        stack::shown(&self.items, self.shown).and_then(Item::approval)
    }

    pub fn key(
        &mut self,
        e: &KeyDownEvent,
        press: Press,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let m = e.keystroke.modifiers;
        if !m.alt || m.control || m.platform || m.shift {
            return false;
        }
        match e.keystroke.key.as_str() {
            "y" | "n" if press == Press::Repeated => {}
            _ if self.items.is_empty() => return false,
            "down" => self.step(1, cx),
            "up" => self.step(-1, cx),
            "y" => self.decide_by_key(Decision::Approved, window, cx),
            "n" => self.decide_by_key(Decision::Denied, window, cx),
            _ => return false,
        }
        true
    }

    fn decide_by_key(&mut self, decision: Decision, window: &mut Window, cx: &mut Context<Self>) {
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
        if self.has_settled(cx) && !folded && controls_visible {
            self.decide(action, decision, window, cx);
        }
    }

    fn decide_by_click(
        &mut self,
        click: &ClickEvent,
        action: ActionId,
        decision: Decision,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if click.click_count() == 1 {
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

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>, open: Open) {
        self.focus_composer(window, cx);
        if let Some(main) = self.main.upgrade() {
            main.update(cx, |main, cx| main.follow(open, cx));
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
            widgets::reachable(widgets::tipped(
                widgets::round_button(id, symbol),
                hint.into(),
            ))
            .debug_selector(move || id.to_owned())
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

    fn header(
        &self,
        item: &Item,
        at: usize,
        folded: bool,
        short: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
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
            .py(px(if short { 3. } else { 8. }))
            .child(
                widgets::reachable(widgets::icon_button(
                    "dock-fold",
                    if folded { "Expand" } else { "Collapse" },
                    false,
                ))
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
            .when(short && folded, |d| {
                d.child(Self::folded_line(item).flex_1().min_w_0())
            })
            .child(div().ml_auto().child(self.arrows(at, cx)))
            .into_any_element()
    }

    fn folded_line(item: &Item) -> gpui::Div {
        let text = match &item.body {
            Body::Approval(a) => format!("{} wants to {}", a.name, a.what),
            Body::Question(card) => card.body.clone(),
        };
        div()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_color(theme::muted())
            .child(text)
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
            meta = meta.child(link("dock-task", title).on_click(
                cx.listener(move |this, _, window, cx| this.open(window, cx, Open::Task(task))),
            ));
        }
        if let Some(run) = a.run.clone() {
            meta = meta.child(
                link("dock-thread", format!("{}\u{2019}s thread", a.name)).on_click(cx.listener(
                    move |this, _, window, cx| this.open(window, cx, Open::Run(run.clone())),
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
                widgets::reachable(div().id(("question-option", i)))
                    .role(gpui::Role::Button)
                    .aria_label(option.label.clone())
                    .aria_description(option.description.clone())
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
                    .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                        this.focus_composer(window, cx);
                        if e.click_count() == 1 {
                            this.composer.update(cx, |c, cx| c.choose(id, i + 1, cx));
                        }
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
                                    this.open(window, cx, Open::Review(task));
                                }
                            })),
                    )
                }
                Act::Approve if busy => row.child(off("dock-approve-off".into(), "Approve")),
                Act::Approve => row.child(
                    glass::primary("dock-approve", "Approve")
                        .selector("dock-approve")
                        .tip(format!("Approve ({})", alt_key("Y")))
                        .on_click(cx.listener(move |this, e, window, cx| {
                            this.decide_by_click(e, action, Decision::Approved, window, cx)
                        })),
                ),
                Act::Deny | Act::SendBack if busy => row.child(off(
                    "dock-deny-off".into(),
                    if a.merge { "Send back" } else { "Deny" },
                )),
                Act::Deny | Act::SendBack => {
                    let word = if a.merge { "Send back" } else { "Deny" };
                    row.child(
                        widgets::tipped(
                            widgets::button("dock-deny", word),
                            format!("{word} ({})", alt_key("N")).into(),
                        )
                        .debug_selector(|| "dock-deny".into())
                        .on_click(cx.listener(
                            move |this, e, window, cx| {
                                this.decide_by_click(e, action, Decision::Denied, window, cx)
                            },
                        )),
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
            .id(gpui::SharedString::from(format!("dock-{id}")))
            .debug_selector(|| "dock".into())
            .relative()
            .min_h_0()
            .flex()
            .flex_col()
            .rounded(px(12.))
            .bg(theme::raised())
            .child(self.header(&item, at, folded, short, cx));
        if folded {
            card = card.when(!short, |d| {
                d.child(Self::folded_line(&item).flex_none().px(px(12.)).pb(px(8.)))
            });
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
            .min_h_0()
            .max_h(gpui::relative(if short { SHORT_SHARE } else { SHARE }))
            .flex()
            .flex_col()
            .px(px(14.))
            .pt(px(if short { 4. } else { 12. }))
            .child(card)
            .into_any_element()
    }
}
