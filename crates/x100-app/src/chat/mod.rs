pub(crate) mod attach;
mod composer;
pub(crate) mod icons;
pub mod model_picker;
pub mod opening;
mod pick;
mod start;
pub(crate) mod thumbs;

use crate::agents::ThreadPane;
use crate::dock::{Dock, SHARE, SHORT_SHARE};
use crate::session::{Session, SessionEvent};
use crate::tabs::{MainPanel, Open, Tab};
use crate::zoom::px;
pub use composer::Composer;
use gpui::{
    AnyElement, Context, Entity, KeyDownEvent, KeyUpEvent, Subscription, WeakEntity, Window, div,
    prelude::*, relative,
};
pub use model_picker::{ModelCatalog, ModelOption, ModelPicker, ModelSelection, ProviderGroup};
pub use pick::{PickEvent, PickFrom, Picker};
pub use start::StartView;
use x100_client::waiting::Go;
use x100_core::fold::{ChatItem, ProjectState};
use x100_core::id::ProjectId;
use x100_core::message::Route;

pub(crate) fn short_chat(window: &Window) -> bool {
    window.viewport_size().height < px(360.)
}

pub fn started(p: &ProjectState) -> bool {
    p.chat().iter().any(|c| match c.item {
        ChatItem::Message(id) => p
            .message(id)
            .is_some_and(|m| m.message.route == Route::BuilderToLead),
        ChatItem::Report { .. } => false,
    })
}

pub(crate) fn has_card(p: &ProjectState, d: &x100_core::fold::DaemonState) -> bool {
    x100_client::waiting::open(p, d)
        .iter()
        .any(|w| x100_core::need::is_card(&w.kind))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Fresh,
    Repeated,
}

#[derive(Default)]
struct HeldKey(Option<String>);

impl HeldKey {
    fn press(&mut self, e: &KeyDownEvent) -> Press {
        let before = self.0.replace(e.keystroke.key.clone());
        if e.is_held || before == self.0 {
            Press::Repeated
        } else {
            Press::Fresh
        }
    }

    fn release(&mut self, e: &KeyUpEvent) {
        if self.0.as_ref() == Some(&e.keystroke.key) {
            self.0 = None;
        }
    }
}

pub struct ChatView {
    session: Entity<Session>,
    project: ProjectId,
    main: WeakEntity<MainPanel>,
    composer: Entity<Composer>,
    dock: Entity<Dock>,
    held: HeldKey,
    thread: Option<Entity<ThreadPane>>,
    _thread: Vec<Subscription>,
    _subscription: Subscription,
}

impl ChatView {
    pub fn new(
        session: Entity<Session>,
        project: ProjectId,
        main: WeakEntity<MainPanel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let composer = cx.new(|cx| Composer::new(session.clone(), project, cx));
        composer.update(cx, |c, cx| c.focus(window, cx));
        let dock =
            cx.new(|cx| Dock::new(session.clone(), project, composer.clone(), main.clone(), cx));
        composer.update(cx, |c, cx| c.follow(&dock, cx));
        let subscription =
            cx.subscribe_in(
                &session,
                window,
                |this, session, event, window, cx| match event {
                    SessionEvent::Changed(_) => cx.notify(),
                    SessionEvent::FocusLead(project)
                        if *project == this.project
                            && session.read(cx).selected() == Some(*project) =>
                    {
                        this.composer.update(cx, |c, cx| c.focus(window, cx));
                    }
                    _ => {}
                },
            );
        Self {
            session,
            project,
            main,
            composer,
            dock,
            held: HeldKey::default(),
            thread: None,
            _thread: Vec::new(),
            _subscription: subscription,
        }
    }
    pub fn composer(&self) -> &Entity<Composer> {
        &self.composer
    }
    pub fn thread(&self) -> Option<Entity<ThreadPane>> {
        self.thread.clone()
    }
    pub fn dock(&self) -> &Entity<Dock> {
        &self.dock
    }

    fn key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let press = self.held.press(e);
        let dock = self.dock.clone();
        let composer = self.composer.clone();
        if dock.update(cx, |dock, cx| dock.key(e, press, window, cx))
            || composer.update(cx, |composer, cx| composer.key(e, press, window, cx))
        {
            cx.stop_propagation();
        }
    }

    fn go(&mut self, go: &Go, window: &mut Window, cx: &mut Context<Self>) {
        match *go {
            Go::Review(task) => self.follow(Open::Review(task), cx),
            Go::Chat => self.composer.update(cx, |c, cx| c.focus(window, cx)),
            Go::Budget => self.follow(Open::Tab(Tab::Budget), cx),
            Go::Agent(agent) => self.follow(agent.map_or(Open::Tab(Tab::Agents), Open::Agent), cx),
        }
    }

    fn follow(&self, open: Open, cx: &mut Context<Self>) {
        if let Some(main) = self.main.upgrade() {
            main.update(cx, |main, cx| main.follow(open, cx));
        }
    }
}

impl Render for ChatView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dock = self.dock.clone();
        let project_lead = self
            .session
            .read(cx)
            .project(self.project, |p, d| {
                (started(p) || has_card(p, d))
                    .then(|| p.project().map(|p| p.lead))
                    .flatten()
            })
            .flatten();
        let Some(project_lead) = project_lead else {
            return first_run(self.composer.clone().into_any_element());
        };
        if self.thread.is_none() {
            let (session, project, composer) =
                (self.session.clone(), self.project, self.composer.clone());
            let pane = cx.new(|cx| ThreadPane::lead(session, project, project_lead, composer, cx));
            self._thread = vec![
                cx.subscribe(&pane, |this, _, open: &Open, cx| {
                    this.follow(open.clone(), cx)
                }),
                cx.subscribe_in(&pane, window, |this, _, go: &Go, window, cx| {
                    this.go(go, window, cx)
                }),
            ];
            self.thread = Some(pane);
        }
        let thread = self.thread.as_ref().expect("the lead's thread");
        let short = short_chat(window);
        div()
            .size_full()
            .flex()
            .flex_col()
            .capture_key_down(cx.listener(Self::key_down))
            .capture_key_up(cx.listener(|this, e: &KeyUpEvent, _, _| this.held.release(e)))
            .child(
                div()
                    .debug_selector(|| "chat-thread".into())
                    .flex_1()
                    .min_h_0()
                    .child(thread.clone()),
            )
            .child(dock)
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .px(px(14.))
                    .py(px(if short { 6. } else { 14. }))
                    .max_h(relative(1. - if short { SHORT_SHARE } else { SHARE }))
                    .child(self.composer.clone()),
            )
            .into_any_element()
    }
}
fn first_run(composer: AnyElement) -> AnyElement {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .p(px(20.))
        .child(
            div()
                .max_h_full()
                .w(px(600.))
                .max_w_full()
                .flex()
                .flex_col()
                .child(composer),
        )
        .into_any_element()
}
