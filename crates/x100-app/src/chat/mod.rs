pub(crate) mod attach;
mod composer;
pub(crate) mod icons;
pub mod model_picker;
pub mod opening;
mod pick;
mod start;
pub(crate) mod thumbs;

use crate::agents::{PaneEvent, ThreadPane};
use crate::dock::Dock;
use crate::session::{Session, SessionEvent};
use crate::side::SidePanel;
use crate::tabs::{MainPanel, Tab};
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
use x100_core::id::{AgentId, ProjectId};
use x100_core::message::Route;
use x100_core::thread::ThreadKey;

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
    side: WeakEntity<SidePanel>,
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
        side: WeakEntity<SidePanel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let composer = cx.new(|cx| Composer::new(session.clone(), project, cx));
        composer.update(cx, |c, cx| c.focus(window, cx));
        let dock =
            cx.new(|cx| Dock::new(session.clone(), project, composer.clone(), main.clone(), cx));
        composer.update(cx, |c, cx| c.follow(&dock, cx));
        let subscription = cx.subscribe(&session, |_, _, event, cx| {
            if matches!(event, SessionEvent::Changed(_)) {
                cx.notify();
            }
        });
        Self {
            session,
            project,
            main,
            side,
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

    fn pane_event(&mut self, event: &PaneEvent, cx: &mut Context<Self>) {
        let opened = match event {
            PaneEvent::Open(key) => Some(key.clone()),
            PaneEvent::OpenTask(task) => {
                let task = *task;
                self.in_main(cx, move |main, cx| main.open_task(task, cx));
                None
            }
            PaneEvent::OpenRef(found) => {
                let found = *found;
                self.in_main(cx, move |main, cx| main.open_ref(found, cx));
                None
            }
        };
        if let (Some(key), Some(side)) = (opened, self.side.upgrade()) {
            side.update(cx, |side, cx| side.open(key, cx));
        }
    }

    fn go(&mut self, go: &Go, window: &mut Window, cx: &mut Context<Self>) {
        match *go {
            Go::Review(task) => self.in_main(cx, move |main, cx| main.review(task, cx)),
            Go::Chat => self.composer.update(cx, |c, cx| c.focus(window, cx)),
            Go::Budget => self.in_main(cx, |main, cx| main.open(Tab::Budget, cx)),
            Go::Agent(agent) => self.look_at(agent, cx),
        }
    }

    fn look_at(&mut self, agent: Option<AgentId>, cx: &mut Context<Self>) {
        let latest = agent.and_then(|agent| {
            let run = self
                .session
                .read(cx)
                .project(self.project, |p, _| p.latest_run(agent).map(|r| r.run.id))??;
            Some(ThreadKey::run(agent, run))
        });
        if let (Some(key), Some(side)) = (latest, self.side.upgrade()) {
            return side.update(cx, |side, cx| side.open(key, cx));
        }
        self.in_main(cx, move |main, cx| {
            main.open(Tab::Agents, cx);
            if let Some(agent) = agent {
                main.agents().update(cx, |a, cx| a.open_agent(agent, cx));
            }
        });
    }

    fn in_main(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut MainPanel, &mut Context<MainPanel>),
    ) {
        if let Some(main) = self.main.upgrade() {
            main.update(cx, f);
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
                cx.subscribe(&pane, |this, _, event: &PaneEvent, cx| {
                    this.pane_event(event, cx)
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
                    .id("chat-composer-scroll")
                    .flex_none()
                    .px(px(14.))
                    .when(short, |d| {
                        d.py(px(6.)).max_h(relative(0.51)).overflow_y_scroll()
                    })
                    .when(!short, |d| d.py(px(14.)))
                    .child(self.composer.clone()),
            )
            .into_any_element()
    }
}
fn first_run(composer: AnyElement) -> AnyElement {
    div()
        .id("first-chat-scroll")
        .size_full()
        .overflow_y_scroll()
        .child(
            div()
                .min_h_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .p(px(20.))
                .child(div().relative().w(px(600.)).max_w_full().child(composer)),
        )
        .into_any_element()
}
