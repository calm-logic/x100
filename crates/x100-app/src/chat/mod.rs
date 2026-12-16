pub(crate) mod attach;
mod composer;
pub(crate) mod icons;
pub mod model_picker;
mod pick;
mod start;
pub(crate) mod thumbs;

use crate::agents::{LeadChat, Place, ThreadPane};
use crate::dock::{Dock, SHARE, SHORT_SHARE};
use crate::session::{Session, SessionEvent};
use crate::tabs::{MainPanel, Open, Tab};
use crate::zoom::px;
pub use composer::Composer;
pub(crate) use composer::{Side, popover};
use gpui::{
    AnyElement, App, Context, Entity, KeyDownEvent, Subscription, WeakEntity, Window, div,
    prelude::*, relative,
};
pub use model_picker::{ModelCatalog, ModelOption, ModelPicker, ModelSelection, ProviderGroup};
pub use pick::{PickEvent, PickFrom, Picker};
pub use start::StartView;
use x100_client::waiting::Go;
use x100_core::fold::{ChatItem, ProjectState};
use x100_core::id::ProjectId;
use x100_core::message::{ChatTarget, Route};

pub(crate) fn short_chat(window: &Window) -> bool {
    window.viewport_size().height < px(460.)
}

pub fn started(p: &ProjectState) -> bool {
    p.chat().iter().any(|c| match c.item {
        ChatItem::Message(id) => p
            .message(id)
            .is_some_and(|m| m.message.route == Route::BuilderToLead),
        ChatItem::Report { .. } => false,
    })
}

fn title(p: &ProjectState, target: ChatTarget) -> String {
    p.conversations()
        .into_iter()
        .find(|c| c.target == target)
        .map_or_else(|| "New conversation".into(), |c| c.title)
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

pub struct ChatView {
    session: Entity<Session>,
    project: ProjectId,
    conversation: Entity<ChatTarget>,
    main: WeakEntity<MainPanel>,
    composer: Entity<Composer>,
    dock: Entity<Dock>,
    thread: Option<Entity<ThreadPane>>,
    place: Option<Place>,
    _thread: Vec<Subscription>,
    _subscription: Subscription,
}

impl ChatView {
    pub fn new(
        session: Entity<Session>,
        project: ProjectId,
        target: ChatTarget,
        main: WeakEntity<MainPanel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let composer = cx.new(|cx| Composer::new(session.clone(), project, cx));
        composer.update(cx, |c, cx| c.focus(window, cx));
        let conversation = cx.new(|_| target);
        let dock = cx.new(|cx| {
            Dock::new(
                session.clone(),
                project,
                conversation.clone(),
                composer.clone(),
                main.clone(),
                cx,
            )
        });
        composer.update(cx, |c, cx| c.follow(&dock, cx));
        let subscription =
            cx.subscribe_in(
                &session,
                window,
                |this, session, event, window, cx| match event {
                    SessionEvent::Changed(_) => cx.notify(),
                    SessionEvent::FocusLead(project)
                        if *project == this.project
                            && session.read(cx).selected() == Some(*project)
                            && session.read(cx).conversation(*project) == this.target(cx) =>
                    {
                        this.composer.update(cx, |c, cx| c.focus(window, cx));
                    }
                    _ => {}
                },
            );
        Self {
            session,
            project,
            conversation,
            main,
            composer,
            dock,
            thread: None,
            place: None,
            _thread: Vec::new(),
            _subscription: subscription,
        }
    }

    pub fn target(&self, cx: &App) -> ChatTarget {
        *self.conversation.read(cx)
    }

    pub(crate) fn take_over(
        &mut self,
        from: &Entity<ChatView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (before, thread) = from.update(cx, |from, _| {
            from._thread.clear();
            (from.composer.clone(), from.thread.take())
        });
        self.composer.update(cx, |c, cx| {
            c.share_pick(&before, cx);
            c.focus(window, cx);
        });
        let Some(thread) = thread else { return };
        let (chat, place) = (self.lead_chat(), self.place.take());
        let left = thread.update(cx, |pane, cx| pane.turn_to(chat, place, cx));
        from.update(cx, |from, _| from.place = Some(left));
        self.hold(thread, window, cx);
    }

    fn lead_chat(&self) -> LeadChat {
        LeadChat {
            main: self.main.clone(),
            composer: self.composer.clone(),
            conversation: self.conversation.clone(),
        }
    }

    fn hold(&mut self, thread: Entity<ThreadPane>, window: &mut Window, cx: &mut Context<Self>) {
        self._thread = vec![
            cx.subscribe(&thread, |this, _, open: &Open, cx| {
                this.follow(open.clone(), cx)
            }),
            cx.subscribe_in(&thread, window, |this, _, go: &Go, window, cx| {
                this.go(go, window, cx)
            }),
        ];
        self.thread = Some(thread);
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

    pub(crate) fn key_down(
        &mut self,
        e: &KeyDownEvent,
        press: Press,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
            Go::Agent(agent) => self.follow(agent.map_or(Open::Tab(Tab::Tasks), Open::Agent), cx),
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
            let (session, project) = (self.session.clone(), self.project);
            let chat = self.lead_chat();
            let pane = cx.new(|cx| ThreadPane::lead(session, project, project_lead, chat, cx));
            self.hold(pane, window, cx);
        }
        let thread = self.thread.as_ref().expect("the lead's thread");
        conversation(
            thread.clone(),
            Some(dock),
            None,
            Some(self.composer.clone()),
            window,
        )
    }
}

pub(crate) fn conversation(
    thread: Entity<ThreadPane>,
    dock: Option<Entity<Dock>>,
    extra: Option<AnyElement>,
    composer: Option<Entity<Composer>>,
    window: &Window,
) -> AnyElement {
    let short = short_chat(window);
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(thread)
        .children(dock)
        .children(extra)
        .when_some(composer, |view, composer| {
            view.child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .px(px(14.))
                    .py(px(if short { 6. } else { 14. }))
                    .max_h(relative(1. - if short { SHORT_SHARE } else { SHARE }))
                    .child(composer),
            )
        })
        .into_any_element()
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
