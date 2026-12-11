pub(crate) mod attach;
mod composer;
pub(crate) mod icons;
pub mod model_picker;
pub mod opening;
mod pick;
mod start;

use crate::agents::{PaneEvent, ThreadPane};
use crate::dock::Dock;
use crate::session::{Session, SessionEvent};
use crate::side::SidePanel;
use crate::tabs::MainPanel;
use crate::zoom::px;
pub use composer::Composer;
use gpui::{AnyElement, Context, Entity, Subscription, WeakEntity, Window, div, prelude::*};
pub use model_picker::{ModelCatalog, ModelOption, ModelPicker, ModelSelection, ProviderGroup};
pub use pick::{PickEvent, PickFrom, Picker};
pub use start::StartView;
use x100_core::fold::{ChatItem, ProjectState};
use x100_core::id::ProjectId;
use x100_core::message::Route;

pub fn started(p: &ProjectState) -> bool {
    p.chat().iter().any(|c| match c.item {
        ChatItem::Message(id) => p
            .message(id)
            .is_some_and(|m| m.message.route == Route::BuilderToLead),
        ChatItem::Report { .. } => false,
    })
}

pub struct ChatView {
    session: Entity<Session>,
    project: ProjectId,
    main: WeakEntity<MainPanel>,
    side: WeakEntity<SidePanel>,
    composer: Entity<Composer>,
    dock: Entity<Dock>,
    thread: Option<Entity<ThreadPane>>,
    _thread: Option<Subscription>,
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
            thread: None,
            _thread: None,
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
                let place = self
                    .session
                    .read(cx)
                    .project(self.project, |p, _| crate::refs::place(p, found))
                    .flatten();
                match place {
                    Some(crate::refs::Place::Run(key)) => Some(key),
                    _ => {
                        self.in_main(cx, move |main, cx| main.open_ref(found, cx));
                        None
                    }
                }
            }
        };
        if let (Some(key), Some(side)) = (opened, self.side.upgrade()) {
            side.update(cx, |side, cx| side.open(key, cx));
        }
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dock = self.dock.clone();
        let project_lead = self
            .session
            .read(cx)
            .project(self.project, |p, _| {
                started(p).then(|| p.project().map(|p| p.lead)).flatten()
            })
            .flatten();
        let Some(project_lead) = project_lead else {
            return first_run(self.composer.clone().into_any_element(), None, None);
        };
        if self.thread.is_none() {
            let (session, project, composer) =
                (self.session.clone(), self.project, self.composer.clone());
            let pane = cx.new(|cx| ThreadPane::lead(session, project, project_lead, composer, cx));
            self._thread = Some(cx.subscribe(&pane, |this, _, event: &PaneEvent, cx| {
                this.pane_event(event, cx)
            }));
            self.thread = Some(pane);
        }
        let thread = self.thread.as_ref().expect("the lead's thread");
        div()
            .size_full()
            .flex()
            .flex_col()
            .capture_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, window, cx| {
                if this.dock.update(cx, |dock, cx| dock.key(e, window, cx)) {
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .debug_selector(|| "chat-thread".into())
                    .flex_1()
                    .min_h_0()
                    .child(thread.clone()),
            )
            .child(dock)
            .child(div().flex_none().p(px(14.)).child(self.composer.clone()))
            .into_any_element()
    }
}
fn first_run(
    composer: AnyElement,
    below: Option<AnyElement>,
    over: Option<AnyElement>,
) -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .p(px(20.))
        .child(
            div()
                .relative()
                .w(px(600.))
                .max_w_full()
                .child(composer)
                .children(over),
        )
        .children(below)
        .into_any_element()
}
