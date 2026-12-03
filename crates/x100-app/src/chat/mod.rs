//! The chat with the CEO. Before the first message it is the whole window beside the sidebar: the
//! CEO and a box to write in ([`start`] for a project not created yet). After it, the
//! conversation: the builder's messages, the CEO's replies in Markdown, live streaming thoughts and
//! tool calls while the chief works, its questions waiting for an answer, and its reports.

pub(crate) mod attach;
mod composer;
pub(crate) mod icons;
pub mod model_picker;
pub mod opening;
mod pick;
mod start;

use crate::held::HeldStrip;
use crate::session::{Session, SessionEvent};
use crate::tabs::MainPanel;
use crate::team::ThreadPane;
pub use composer::{Composer, Target};
use gpui::{AnyElement, Context, Entity, Subscription, WeakEntity, Window, div, prelude::*, px};
pub use model_picker::{ModelCatalog, ModelOption, ModelPicker, ModelSelection, ProviderGroup};
pub use pick::{PickEvent, PickFrom, Picker};
pub use start::{Opening, StartView};
use x100_core::fold::{ChatItem, ProjectState};
use x100_core::id::ProjectId;
use x100_core::message::Route;

/// Whether the builder has sent the project's first message.
pub fn started(p: &ProjectState) -> bool {
    p.chat().iter().any(|c| match c.item {
        ChatItem::Message(id) => p
            .message(id)
            .is_some_and(|m| m.message.route == Route::BuilderToCeo),
        ChatItem::Report { .. } => false,
    })
}

pub struct ChatView {
    session: Entity<Session>,
    project: ProjectId,
    main: WeakEntity<MainPanel>,
    composer: Entity<Composer>,
    held: Entity<HeldStrip>,
    thread: Option<Entity<ThreadPane>>,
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
        let composer = cx.new(|cx| Composer::new(session.clone(), Target::Project(project), cx));
        composer.update(cx, |c, cx| c.focus(window, cx));
        let held = cx.new(|cx| HeldStrip::new(session.clone(), project, cx));
        let subscription = cx.subscribe(&session, |_, _, event, cx| {
            if matches!(event, SessionEvent::Changed(_)) {
                cx.notify();
            }
        });
        Self {
            session,
            project,
            main,
            composer,
            held,
            thread: None,
            _subscription: subscription,
        }
    }
    pub fn composer(&self) -> &Entity<Composer> {
        &self.composer
    }
    pub fn thread(&self) -> Option<Entity<ThreadPane>> {
        self.thread.clone()
    }
    pub fn held(&self) -> &Entity<HeldStrip> {
        &self.held
    }
}

impl Render for ChatView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let chief = self
            .session
            .read(cx)
            .project(self.project, |p, _| {
                started(p).then(|| p.project().map(|p| p.ceo)).flatten()
            })
            .flatten();
        let Some(chief) = chief else {
            return first_run(self.composer.clone().into_any_element(), None, None);
        };
        let thread = self.thread.get_or_insert_with(|| {
            cx.new(|cx| {
                let mut pane = ThreadPane::new(self.session.clone(), self.project, chief, cx);
                pane.for_chat(self.composer.clone(), self.main.clone());
                pane
            })
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().child(thread.clone()))
            .child(self.held.clone())
            .child(div().flex_none().p(px(14.)).child(self.composer.clone()))
            .into_any_element()
    }
}
/// Before a project's first message: the box to write in, and anything that goes under it. The work
/// starts here, so there is no mascot over it.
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
