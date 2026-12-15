mod raw;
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

pub struct AgentsView {
    session: Entity<Session>,
    project: ProjectId,
    collapsed: BTreeSet<RunId>,
    pane: Option<Entity<ThreadPane>>,
    _pane_subscriptions: Vec<Subscription>,
    input: Entity<crate::input::TextInput>,
    sending: Option<crate::notice::Outcome>,
    task_target: Option<TaskId>,
    _subscriptions: Vec<Subscription>,
}

impl gpui::EventEmitter<AgentsEvent> for AgentsView {}

impl AgentsView {
    pub fn new(session: Entity<Session>, project: ProjectId, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| {
            if let SessionEvent::Changed(change) = event {
                this.changed(change, cx);
            }
        });
        let input = cx.new(|cx| crate::input::TextInput::new("Message this agent", true, cx));
        let submit = cx.subscribe(&input, |this, _, event, cx| {
            if *event == crate::input::InputEvent::Submit {
                this.send(cx);
            }
        });
        Self {
            session,
            project,
            collapsed: BTreeSet::new(),
            pane: None,
            _pane_subscriptions: Vec::new(),
            input,
            sending: None,
            task_target: None,
            _subscriptions: vec![subscription, submit],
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

    pub fn pane(&self) -> Option<Entity<ThreadPane>> {
        self.pane.clone()
    }

    pub fn opened(&self, cx: &gpui::App) -> Option<ThreadKey> {
        self.pane.as_ref().and_then(|p| p.read(cx).opened())
    }

    pub fn focus(&self, cx: &gpui::App) -> Option<AgentId> {
        self.pane.as_ref().map(|p| p.read(cx).agent())
    }

    pub fn draft(&self, cx: &gpui::App) -> String {
        self.input.read(cx).text().to_owned()
    }

    pub fn task_target(&self) -> Option<TaskId> {
        self.task_target
    }

    pub fn aim_at_task(&mut self, task: Option<TaskId>, cx: &mut Context<Self>) {
        self.task_target = task;
        cx.notify();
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
        let agent_changed = self.focus(cx) != Some(key.agent);
        let pane =
            cx.new(|cx| ThreadPane::run(self.session.clone(), self.project, key, Host::Agents, cx));
        self._pane_subscriptions = vec![
            cx.observe(&pane, |_, _, cx| cx.notify()),
            cx.subscribe(&pane, |this, _, event: &PaneEvent, cx| {
                this.pane_event(event, cx)
            }),
        ];
        self.pane = Some(pane);
        if agent_changed {
            self.task_target = None;
            self.sending = None;
            self.input.update(cx, |i, cx| i.set_text("", cx));
        }
        cx.notify();
    }

    fn pane_event(&mut self, event: &PaneEvent, cx: &mut Context<Self>) {
        match event {
            PaneEvent::Open(key) => self.open_run(key.clone(), cx),
            PaneEvent::OpenTask(task) => cx.emit(AgentsEvent::OpenTask(*task)),
            PaneEvent::OpenRef(found) => cx.emit(AgentsEvent::OpenRef(*found)),
        }
    }

    fn changed(&mut self, change: &Change, cx: &mut Context<Self>) {
        let ours = match change {
            Change::Project { project, changes } => {
                *project == self.project && changes.parts.contains(&ProjectPart::Team)
            }
            Change::Reset | Change::Daemon(_) => true,
            Change::Connection { .. } => false,
        };
        if !ours {
            return;
        }
        if let Some(agent) = self.focus(cx) {
            let current = self
                .state(cx, |p| p.current_task(agent).map(|r| r.task.id))
                .flatten();
            if self.task_target.is_some_and(|t| Some(t) != current) {
                self.task_target = None;
            }
        }
        cx.notify();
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
            .flex_none()
            .w(px(TREE_WIDTH))
            .h_full()
            .py(px(6.))
            .border_r_1()
            .border_color(theme::line())
            .overflow_y_scroll()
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

    fn send(&mut self, cx: &mut Context<Self>) {
        let Some(agent) = self.focus(cx) else { return };
        let body = self.input.read(cx).text().to_owned();
        if body.trim().is_empty() || self.sending == Some(crate::notice::Outcome::Working) {
            return;
        }
        let project = self.project;
        let client = self.session.read(cx).client().clone();
        let current = self
            .state(cx, |p| p.current_task(agent).map(|r| r.task.id))
            .flatten();
        let target = self.task_target.filter(|t| Some(*t) == current);
        self.task_target = target;
        let draft = body.clone();
        self.sending = Some(crate::notice::Outcome::Working);
        crate::notice::run(
            cx,
            async move {
                if let Some(task) = target {
                    client
                        .comment(project, x100_core::comment::Target::Task(task), body, None)
                        .await
                        .map(|_| ())
                } else {
                    client.steer(project, agent, body, vec![]).await
                }
            },
            move |this, result, cx| {
                if this.focus(cx) == Some(agent) {
                    if result.is_ok() && this.input.read(cx).text() == draft {
                        this.input.update(cx, |i, cx| i.set_text("", cx));
                    }
                    this.sending = result.err();
                    cx.notify();
                }
            },
        );
        cx.notify();
    }

    fn detail(&self, pane: Entity<ThreadPane>, cx: &mut Context<Self>) -> AnyElement {
        let agent = pane.read(cx).agent();
        let task_id = self
            .state(cx, |p| p.current_task(agent).map(|t| t.task.id))
            .flatten();
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().child(pane))
            .children(task_id.map(|id| {
                widgets::clickable("message-target")
                    .debug_selector(|| "message-target".into())
                    .px(px(16.))
                    .py(px(4.))
                    .child(if self.task_target == Some(id) {
                        "To current task ▾"
                    } else {
                        "To agent ▾"
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.task_target = (this.task_target != Some(id)).then_some(id);
                        cx.notify();
                    }))
            }))
            .child(crate::thread::composer(
                &self.input,
                self.sending.as_ref(),
                if task_id.is_some() && self.task_target == task_id {
                    "Send to current task"
                } else {
                    "Send to agent"
                },
                cx.listener(|this, _, _, cx| this.send(cx)),
            ))
            .into_any_element()
    }
}

impl Render for AgentsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tree = self.tree(cx);
        let detail = match self.pane.clone() {
            Some(pane) => self.detail(pane, cx),
            None => div()
                .debug_selector(|| "agents-hint".into())
                .flex_1()
                .p(px(16.))
                .text_size(px(theme::SMALL))
                .text_color(theme::dim())
                .child("Select a run to read its thread.")
                .into_any_element(),
        };
        div()
            .id("agents")
            .size_full()
            .flex()
            .child(tree)
            .child(detail)
    }
}
