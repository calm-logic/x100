use crate::zoom::px;
use gpui::{AnyElement, Context, Entity, Subscription, WeakEntity, Window, div, prelude::*};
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

pub const SHARE: f32 = 0.32;
pub const DEPTH: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    Run(ThreadKey),
    Task(TaskId),
}

enum Shown {
    Run(Entity<ThreadPane>),
    Task(Entity<ThreadView>),
}

pub struct SidePanel {
    session: Entity<Session>,
    project: ProjectId,
    main: WeakEntity<MainPanel>,
    stack: Vec<Entry>,
    shown: Option<Shown>,
    _shown: Vec<Subscription>,
}

impl SidePanel {
    pub fn new(session: Entity<Session>, project: ProjectId, main: WeakEntity<MainPanel>) -> Self {
        Self {
            session,
            project,
            main,
            stack: Vec::new(),
            shown: None,
            _shown: Vec::new(),
        }
    }

    pub fn is_open(&self) -> bool {
        !self.stack.is_empty()
    }

    pub fn stack(&self) -> &[Entry] {
        &self.stack
    }

    pub fn pane(&self) -> Option<Entity<ThreadPane>> {
        match &self.shown {
            Some(Shown::Run(pane)) => Some(pane.clone()),
            _ => None,
        }
    }

    pub fn open(&mut self, key: ThreadKey, cx: &mut Context<Self>) {
        self.stack.clear();
        self.push(Entry::Run(key), cx);
    }

    pub fn push(&mut self, entry: Entry, cx: &mut Context<Self>) {
        if self.stack.last() == Some(&entry) {
            return;
        }
        self.stack.push(entry);
        if self.stack.len() > DEPTH {
            self.stack.remove(0);
        }
        self.show(cx);
    }

    pub fn back(&mut self, cx: &mut Context<Self>) -> bool {
        if self.stack.len() < 2 {
            return false;
        }
        self.stack.pop();
        self.show(cx);
        true
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.stack.clear();
        self.show(cx);
    }

    pub fn promote(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.stack.last().cloned() else {
            return;
        };
        if let Some(main) = self.main.upgrade() {
            main.update(cx, |main, cx| match entry {
                Entry::Run(key) => main.open_run(key, cx),
                Entry::Task(task) => main.open_task(task, cx),
            });
        }
        self.close(cx);
    }

    fn show(&mut self, cx: &mut Context<Self>) {
        let (session, project) = (self.session.clone(), self.project);
        self._shown.clear();
        self.shown = match self.stack.last().cloned() {
            None => None,
            Some(Entry::Run(key)) => {
                let pane = cx.new(|cx| ThreadPane::run(session, project, key, Host::Side, cx));
                self._shown = vec![
                    cx.observe(&pane, |_, _, cx| cx.notify()),
                    cx.subscribe(&pane, |this, _, event: &PaneEvent, cx| match event {
                        PaneEvent::Open(key) => this.push(Entry::Run(key.clone()), cx),
                        PaneEvent::OpenTask(task) => this.push(Entry::Task(*task), cx),
                        PaneEvent::OpenRef(found) => this.open_ref(*found, cx),
                    }),
                ];
                Some(Shown::Run(pane))
            }
            Some(Entry::Task(task)) => {
                let view = cx.new(|cx| ThreadView::new(session, project, Target::Task(task), cx));
                self._shown = vec![
                    cx.observe(&view, |_, _, cx| cx.notify()),
                    cx.subscribe(&view, |this, _, event: &ThreadEvent, cx| {
                        this.thread_event(event, cx)
                    }),
                ];
                Some(Shown::Task(view))
            }
        };
        cx.notify();
    }

    pub fn open_ref(&mut self, found: Ref, cx: &mut Context<Self>) {
        let place = self
            .session
            .read(cx)
            .project(self.project, |p, _| crate::refs::place(p, found))
            .flatten();
        match place {
            Some(Place::Run(key)) => self.push(Entry::Run(key), cx),
            Some(Place::Task(task)) => self.push(Entry::Task(task), cx),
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
            .child(
                button("side-promote", "Open in Agents")
                    .on_click(cx.listener(|this, _, _, cx| this.promote(cx))),
            )
            .child(
                button("side-close", "\u{2715}")
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            )
            .into_any_element()
    }
}

impl Render for SidePanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match &self.shown {
            Some(Shown::Run(pane)) => pane.clone().into_any_element(),
            Some(Shown::Task(view)) => view.clone().into_any_element(),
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
