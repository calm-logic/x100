mod raw;
mod run;
mod threads;

use std::collections::BTreeSet;

use crate::zoom::px;
use gpui::{
    AnyElement, Context, Entity, FontWeight, MouseButton, Subscription, Window, div, prelude::*,
};
use x100_client::Change;
use x100_client::team_view::{self, RunNode};
use x100_core::fold::{ProjectPart, ProjectState, RunPhase};
use x100_core::id::{AgentId, ProjectId, RunId, TaskId};
use x100_core::thread::ThreadKey;

pub use raw::{RawShown, RawState};
pub use run::{Drafts, RunView};
pub use threads::{CardShown, Host, ItemShown, PaneEvent, ThreadPane};

use crate::markdown::Ref;
use crate::select;
use crate::session::{Session, SessionEvent};
use crate::{theme, widgets};

pub const TREE_WIDTH: f32 = 260.;
pub const INDENT: f32 = 16.;

pub enum AgentsEvent {
    OpenTask(TaskId),
    OpenRef(Ref),
}

pub struct Dismiss;

pub struct AgentsView {
    session: Entity<Session>,
    project: ProjectId,
    collapsed: BTreeSet<RunId>,
    drafts: Entity<Drafts>,
    run: Option<(Entity<RunView>, Vec<Subscription>)>,
    _subscription: Subscription,
}

impl gpui::EventEmitter<AgentsEvent> for AgentsView {}

impl AgentsView {
    pub fn new(
        session: Entity<Session>,
        project: ProjectId,
        drafts: Entity<Drafts>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| {
            let SessionEvent::Changed(change) = event else {
                return;
            };
            let ours = match change {
                Change::Project { project, changes } => {
                    *project == this.project && changes.parts.contains(&ProjectPart::Team)
                }
                Change::Reset | Change::Daemon(_) => true,
                Change::Connection { .. } => false,
            };
            if ours {
                cx.notify();
            }
        });
        Self {
            session,
            project,
            collapsed: BTreeSet::new(),
            drafts,
            run: None,
            _subscription: subscription,
        }
    }

    fn state<R>(&self, cx: &gpui::App, f: impl FnOnce(&ProjectState) -> R) -> Option<R> {
        self.session.read(cx).project(self.project, |p, _| f(p))
    }

    pub fn is_collapsed(&self, run: RunId) -> bool {
        self.collapsed.contains(&run)
    }

    pub fn toggle(&mut self, run: RunId, cx: &mut Context<Self>) {
        if !self.collapsed.remove(&run) {
            self.collapsed.insert(run);
        }
        cx.notify();
    }

    pub fn run(&self) -> Option<&Entity<RunView>> {
        self.run.as_ref().map(|(run, _)| run)
    }

    pub fn pane(&self, cx: &gpui::App) -> Option<Entity<ThreadPane>> {
        self.run().map(|r| r.read(cx).pane().clone())
    }

    pub fn opened(&self, cx: &gpui::App) -> Option<ThreadKey> {
        self.pane(cx)?.read(cx).opened()
    }

    pub fn focus(&self, cx: &gpui::App) -> Option<AgentId> {
        self.run().map(|r| r.read(cx).agent())
    }

    pub fn open_agent(&mut self, agent: AgentId, cx: &mut Context<Self>) {
        let latest = self
            .state(cx, |p| p.latest_run(agent).map(|r| r.run.id))
            .flatten();
        if let Some(run) = latest {
            self.open_run(ThreadKey::run(agent, run), cx);
        }
    }

    pub fn open_run(&mut self, key: ThreadKey, cx: &mut Context<Self>) {
        if self.opened(cx).as_ref() == Some(&key) {
            return;
        }
        let (session, project, drafts) = (self.session.clone(), self.project, self.drafts.clone());
        let run = cx.new(|cx| RunView::new(session, project, key, Host::Agents, drafts, cx));
        let subscriptions = vec![
            cx.observe(&run, |_, _, cx| cx.notify()),
            cx.subscribe(&run, |this, _, event: &PaneEvent, cx| {
                this.pane_event(event, cx)
            }),
            cx.subscribe(&run, |this, _, _: &Dismiss, cx| this.close_run(cx)),
        ];
        self.run = Some((run, subscriptions));
        cx.notify();
    }

    pub fn close_run(&mut self, cx: &mut Context<Self>) {
        self.run = None;
        cx.notify();
    }

    pub fn escape(&mut self, typing: bool, window: &Window, cx: &mut Context<Self>) {
        let Some(run) = self.run() else { return };
        let run = run.read(cx);
        if run.is_writing(window, cx) || (typing && !run.has_focus(window, cx)) {
            return;
        }
        self.close_run(cx);
    }

    fn pane_event(&mut self, event: &PaneEvent, cx: &mut Context<Self>) {
        match event {
            PaneEvent::Open(key) => self.open_run(key.clone(), cx),
            PaneEvent::OpenTask(task) => cx.emit(AgentsEvent::OpenTask(*task)),
            PaneEvent::OpenRef(found) => cx.emit(AgentsEvent::OpenRef(*found)),
        }
    }

    fn tree(&self, cx: &mut Context<Self>) -> AnyElement {
        let opened = self.opened(cx).map(|k| k.run);
        let nodes = self
            .session
            .read(cx)
            .project(self.project, |p, d| {
                let cap = d.settings().build_output_cap;
                team_view::tree(p, &self.collapsed)
                    .into_iter()
                    .map(|node| (team_view::builds(p, cap, &node), node))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        div()
            .id("agents-tree")
            .debug_selector(|| "agents-tree".into())
            .h_full()
            .py(px(6.))
            .overflow_y_scroll()
            .map(|d| match opened {
                Some(_) => d
                    .flex_none()
                    .w(px(TREE_WIDTH))
                    .border_r_1()
                    .border_color(theme::line()),
                None => d.flex_1().min_w_0(),
            })
            .children(
                nodes
                    .into_iter()
                    .map(|(builds, node)| self.node(node, builds, opened, cx)),
            )
            .into_any_element()
    }

    fn node(
        &self,
        node: RunNode,
        builds: Option<String>,
        opened: Option<RunId>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let run = node.run;
        let key = node.key();
        let colour = match node.phase {
            RunPhase::Working => theme::live(),
            RunPhase::Waiting | RunPhase::Opened => theme::link(),
            RunPhase::Failed => theme::error(),
            RunPhase::Warm | RunPhase::Ended => theme::dim(),
        };
        let chevron = (node.children > 0).then(|| {
            widgets::clickable(format!("toggle-{run}"))
                .debug_selector(move || format!("toggle-{run}"))
                .flex_none()
                .w(px(14.))
                .text_size(px(theme::TINY))
                .text_color(theme::muted())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle(run, cx);
                    }),
                )
                .child(if node.collapsed {
                    "\u{25b8}"
                } else {
                    "\u{25be}"
                })
        });
        widgets::clickable_active(format!("run-{run}"), opened == Some(run))
            .debug_selector(move || format!("run-{run}"))
            .w_full()
            .flex()
            .items_center()
            .gap(px(6.))
            .pl(px(8. + node.depth as f32 * INDENT))
            .pr(px(8.))
            .py(px(4.))
            .text_size(px(theme::SMALL))
            .when(opened == Some(run), |d| d.bg(theme::selected()))
            .child(div().flex_none().w(px(14.)).children(chevron))
            .child(widgets::dot(7., colour))
            .child(
                div()
                    .debug_selector(move || format!("node-{run}"))
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .font_weight(FontWeight::MEDIUM)
                    .when(node.idle, |d| d.text_color(theme::muted()))
                    .child(select::label(node.label)),
            )
            .child(
                div()
                    .debug_selector(move || format!("node-state-{run}"))
                    .flex_none()
                    .text_size(px(theme::TINY))
                    .text_color(theme::dim())
                    .child(team_view::phase_word(node.phase)),
            )
            .children(builds.map(|builds| {
                div()
                    .debug_selector(move || format!("node-builds-{run}"))
                    .flex_shrink(1.)
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(theme::TINY))
                    .text_color(theme::dim())
                    .child(builds)
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| this.open_run(key.clone(), cx)),
            )
            .into_any_element()
    }
}

impl Render for AgentsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let run = self.run().cloned();
        let detail = run.map(|run| div().flex_1().min_w_0().h_full().child(run));
        div()
            .id("agents")
            .size_full()
            .flex()
            .child(self.tree(cx))
            .children(detail)
    }
}
