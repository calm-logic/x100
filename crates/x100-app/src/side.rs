use crate::zoom::px;
use gpui::{AnyElement, Context, Entity, Subscription, WeakEntity, Window, div, prelude::*};
use x100_client::team_view::RUN_STACK_DEPTH;
use x100_core::comment::Target;
use x100_core::id::{ProjectId, TaskId};
use x100_core::thread::ThreadKey;

use crate::agents::{Host, PaneEvent, ThreadPane};
use crate::markdown::Ref;
use crate::refs::Place;
use crate::session::Session;
use crate::tabs::MainPanel;
use crate::thread::{ThreadEvent, ThreadView};
use crate::{theme, widgets};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    Run(ThreadKey),
    Task(TaskId),
    File(crate::found::FileTarget),
}

enum Shown {
    Run(Entity<ThreadPane>),
    Task(Entity<ThreadView>),
    File(Entity<crate::viewer::FileView>),
}

struct Opened {
    entry: Entry,
    shown: Shown,
    _subscriptions: Vec<Subscription>,
}

pub struct SidePanel {
    session: Entity<Session>,
    project: ProjectId,
    main: WeakEntity<MainPanel>,
    stack: Vec<Opened>,
}

impl SidePanel {
    pub fn new(session: Entity<Session>, project: ProjectId, main: WeakEntity<MainPanel>) -> Self {
        Self {
            session,
            project,
            main,
            stack: Vec::new(),
        }
    }

    pub fn is_open(&self) -> bool {
        !self.stack.is_empty()
    }

    pub fn stack(&self) -> Vec<Entry> {
        self.stack.iter().map(|o| o.entry.clone()).collect()
    }

    pub fn file(&self) -> Option<Entity<crate::viewer::FileView>> {
        match self.stack.last().map(|o| &o.shown) {
            Some(Shown::File(view)) => Some(view.clone()),
            _ => None,
        }
    }

    pub fn pane(&self) -> Option<Entity<ThreadPane>> {
        match self.stack.last().map(|o| &o.shown) {
            Some(Shown::Run(pane)) => Some(pane.clone()),
            _ => None,
        }
    }

    pub fn open(&mut self, key: ThreadKey, cx: &mut Context<Self>) {
        self.stack.clear();
        self.push(Entry::Run(key), cx);
    }

    pub fn hidden(&mut self, cx: &mut Context<Self>) {
        for opened in &self.stack {
            if let Shown::File(view) = &opened.shown {
                view.update(cx, |v, cx| v.hide(cx));
            }
        }
    }

    pub fn push(&mut self, entry: Entry, cx: &mut Context<Self>) {
        if let Entry::File(target) = &entry
            && target.is_media(&self.session, cx)
        {
            crate::lightbox::open_target(&self.session, target.clone(), cx);
            return;
        }
        if self.stack.last().is_some_and(|o| o.entry == entry) {
            return;
        }
        self.hidden(cx);
        let opened = self.opened(entry, cx);
        self.stack.push(opened);
        if self.stack.len() > RUN_STACK_DEPTH {
            self.stack.remove(0);
        }
        cx.notify();
    }

    pub fn back(&mut self, cx: &mut Context<Self>) -> bool {
        if self.stack.len() < 2 {
            return false;
        }
        self.stack.pop();
        cx.notify();
        true
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.stack.clear();
        cx.notify();
    }

    pub fn promote(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.stack.last().map(|o| o.entry.clone()) else {
            return;
        };
        if let Some(main) = self.main.upgrade() {
            main.update(cx, |main, cx| match entry {
                Entry::Run(key) => main.open_run(key, cx),
                Entry::Task(task) => main.open_task(task, cx),
                Entry::File(_) => {}
            });
        }
        self.close(cx);
    }

    fn opened(&self, entry: Entry, cx: &mut Context<Self>) -> Opened {
        let (session, project) = (self.session.clone(), self.project);
        let (shown, subscriptions) = match &entry {
            Entry::Run(key) => {
                let key = key.clone();
                let pane = cx.new(|cx| ThreadPane::run(session, project, key, Host::Side, cx));
                let subscriptions = vec![
                    cx.observe(&pane, |_, _, cx| cx.notify()),
                    cx.subscribe(&pane, |this, _, event: &PaneEvent, cx| match event {
                        PaneEvent::Open(key) => this.push(Entry::Run(key.clone()), cx),
                        PaneEvent::OpenTask(task) => this.push(Entry::Task(*task), cx),
                        PaneEvent::OpenRef(found) => this.open_ref(*found, cx),
                    }),
                ];
                (Shown::Run(pane), subscriptions)
            }
            Entry::Task(task) => {
                let task = *task;
                let view = cx.new(|cx| ThreadView::new(session, project, Target::Task(task), cx));
                let subscriptions = vec![
                    cx.observe(&view, |_, _, cx| cx.notify()),
                    cx.subscribe(&view, |this, _, event: &ThreadEvent, cx| {
                        this.thread_event(event, cx)
                    }),
                ];
                (Shown::Task(view), subscriptions)
            }
            Entry::File(target) => {
                let target = target.clone();
                let view = cx.new(|cx| crate::viewer::FileView::new(session, target, cx));
                let view_id = view.entity_id();
                let subscriptions = vec![
                    cx.observe(&view, |_, _, cx| cx.notify()),
                    cx.subscribe(
                        &view,
                        move |this, _, event: &crate::viewer::FileEvent, cx| match event {
                            crate::viewer::FileEvent::PromoteMedia(loaded) => {
                                this.stack.retain(|o| match &o.shown {
                                    Shown::File(v) => v.entity_id() != view_id,
                                    _ => true,
                                });
                                crate::lightbox::open_loaded(&this.session, loaded.clone(), cx);
                                cx.notify();
                            }
                        },
                    ),
                ];
                (Shown::File(view), subscriptions)
            }
        };
        Opened {
            entry,
            shown,
            _subscriptions: subscriptions,
        }
    }

    pub fn open_ref(&mut self, found: Ref, cx: &mut Context<Self>) {
        match crate::refs::resolve(&self.session, self.project, found, cx) {
            Some(Place::Run(key)) => self.push(Entry::Run(key), cx),
            Some(Place::Task(task)) => self.push(Entry::Task(task), cx),
            Some(Place::File(target)) => self.push(Entry::File(target), cx),
            _ => self.in_main(cx, |main, cx| main.open_ref(found, cx)),
        }
    }

    fn thread_event(&mut self, event: &ThreadEvent, cx: &mut Context<Self>) {
        match event {
            ThreadEvent::Close => {
                self.back(cx);
            }
            ThreadEvent::OpenRun(key) => self.push(Entry::Run(key.clone()), cx),
            ThreadEvent::OpenTask(task) => self.push(Entry::Task(*task), cx),
            ThreadEvent::OpenRef(found) => self.open_ref(*found, cx),
            ThreadEvent::Open(on) => {
                let on = on.clone();
                self.in_main(cx, move |main, cx| main.open_thread(on, cx));
            }
            ThreadEvent::OpenSpec(link) => {
                let link = link.clone();
                self.in_main(cx, move |main, cx| main.open_spec(&link, cx));
            }
            ThreadEvent::Review(task) => {
                let task = *task;
                self.in_main(cx, move |main, cx| main.review(task, cx));
            }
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

    fn bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let button = |id: &'static str, text: &'static str| {
            widgets::clickable(id)
                .debug_selector(move || id.into())
                .flex_none()
                .px(px(8.))
                .py(px(3.))
                .rounded(px(6.))
                .child(text)
        };
        let deep = self.stack.len();
        let file = matches!(self.stack.last().map(|o| &o.shown), Some(Shown::File(_)));
        div()
            .debug_selector(|| "side-bar".into())
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(8.))
            .py(px(6.))
            .border_b_1()
            .border_color(theme::line())
            .text_size(px(theme::SMALL))
            .text_color(theme::muted())
            .when(deep > 1, |d| {
                d.child(button("side-back", "\u{2190} Back").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.back(cx);
                    },
                )))
            })
            .child(div().flex_1())
            .when(!file, |d| {
                d.child(
                    button("side-promote", "Open in Agents")
                        .on_click(cx.listener(|this, _, _, cx| this.promote(cx))),
                )
            })
            .child(
                button("side-close", "\u{2715}")
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            )
            .into_any_element()
    }
}

impl Render for SidePanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.stack.last().map(|o| &o.shown) {
            Some(Shown::Run(pane)) => pane.clone().into_any_element(),
            Some(Shown::Task(view)) => view.clone().into_any_element(),
            Some(Shown::File(view)) => view.clone().into_any_element(),
            None => div().into_any_element(),
        };
        div()
            .debug_selector(|| "side-panel".into())
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::bg())
            .border_l_1()
            .border_r_1()
            .border_color(theme::line())
            .child(self.bar(cx))
            .child(div().flex_1().min_h_0().child(body))
    }
}
