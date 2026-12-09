mod raw;
mod row;
mod threads;

use crate::zoom::px;
use gpui::{
    AnyElement, Context, Entity, FontWeight, MouseButton, Subscription, Window, div, prelude::*,
};
use x100_client::Change;
use x100_core::fold::{ProjectPart, ProjectState};
use x100_core::id::{AgentId, ProjectId};

pub use raw::{RawShown, RawState};
pub use row::{AgentHeader, AgentModel};
pub use threads::{ItemShown, ThreadPane};

use crate::reflection::Reflection;
use crate::select;
use crate::session::{Session, SessionEvent};
use crate::{theme, widgets};

pub struct TeamView {
    session: Entity<Session>,
    project: ProjectId,
    focus: Option<AgentId>,
    header: Option<Entity<AgentHeader>>,
    threads: Option<Entity<ThreadPane>>,
    _threads_observer: Option<Subscription>,
    reflection: Option<Entity<Reflection>>,
    input: Entity<crate::input::TextInput>,
    sending: Option<crate::notice::Outcome>,
    task_target: Option<x100_core::id::TaskId>,
    idle_expanded: bool,
    _subscriptions: Vec<Subscription>,
}

impl TeamView {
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
        let mut view = Self {
            input,
            sending: None,
            task_target: None,
            session,
            project,
            focus: None,
            header: None,
            threads: None,
            _threads_observer: None,
            reflection: None,
            idle_expanded: false,
            _subscriptions: vec![subscription, submit],
        };
        view.relist(cx);
        view
    }

    pub fn focus(&self) -> Option<AgentId> {
        self.focus
    }

    pub fn header(&self) -> Option<Entity<AgentHeader>> {
        self.header.clone()
    }

    pub fn draft(&self, cx: &gpui::App) -> String {
        self.input.read(cx).text().to_owned()
    }

    pub fn task_target(&self) -> Option<x100_core::id::TaskId> {
        self.task_target
    }

    pub fn aim_at_task(&mut self, task: Option<x100_core::id::TaskId>, cx: &mut Context<Self>) {
        self.task_target = task;
        cx.notify();
    }

    pub fn drilled(&self) -> bool {
        self.focus.is_some()
    }

    pub fn threads(&self) -> Option<Entity<ThreadPane>> {
        self.threads.clone()
    }

    pub fn reflection(&self) -> Option<Entity<Reflection>> {
        self.reflection.clone()
    }

    pub fn open(&mut self, agent: Option<AgentId>, cx: &mut Context<Self>) {
        let lead = self.state(cx, |s| s.project().map(|p| p.lead)).flatten();
        let normalized = agent.filter(|a| Some(*a) != lead);
        self.focus_on(normalized, cx);
    }

    pub fn open_thread(&mut self, agent: AgentId, cx: &mut Context<Self>) {
        self.focus_on(Some(agent), cx);
    }

    fn focus_on(&mut self, normalized: Option<AgentId>, cx: &mut Context<Self>) {
        self.focus = normalized;
        self.task_target = None;
        self.sending = None;
        self.input.update(cx, |i, cx| i.set_text("", cx));
        self.header = None;
        self.threads = None;
        self._threads_observer = None;
        self.reflection = None;
        self.relist(cx);
        cx.notify();
    }

    fn state<R>(&self, cx: &Context<Self>, f: impl FnOnce(&ProjectState) -> R) -> Option<R> {
        self.session.read(cx).project(self.project, |p, _| f(p))
    }

    fn relist(&mut self, cx: &mut Context<Self>) {
        let focus = self.focus;
        let Some(agent) =
            focus.or_else(|| self.state(cx, |p| p.project().map(|pr| pr.lead)).flatten())
        else {
            return;
        };
        let session = self.session.clone();
        let project = self.project;
        if self
            .header
            .as_ref()
            .is_none_or(|h| h.read(cx).agent() != agent)
        {
            self.header = Some(cx.new(|cx| AgentHeader::new(session.clone(), project, agent, cx)));
        }
        if self.reflection.is_none() {
            self.reflection =
                Some(cx.new(|cx| Reflection::new(session.clone(), project, agent, cx)));
        }
        if focus.is_some() && self.threads.is_none() {
            let threads = cx.new(|cx| ThreadPane::new(session, project, agent, cx));
            self._threads_observer = Some(cx.observe(&threads, |_, _, cx| cx.notify()));
            self.threads = Some(threads);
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
        if let Some(header) = &self.header {
            header.update(cx, |h, cx| h.refresh(cx));
        }
        if let Some(agent) = self.focus {
            let current = self
                .state(cx, |p| p.current_task(agent).map(|r| r.task.id))
                .flatten();
            if self.task_target.is_some_and(|t| Some(t) != current) {
                self.task_target = None;
            }
        }
        self.relist(cx);
        cx.notify();
    }

    fn breadcrumbs(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let focus = self.focus?;
        let above = self
            .state(cx, |p| {
                let mut trail = p.trail(focus);
                trail.pop();
                trail
                    .into_iter()
                    .filter_map(|a| {
                        let r = p.agent(a)?;
                        Some((a, r.name.clone()))
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let project_lead =
            self.state(cx, |p| p.project().map(|pr| pr.lead)).flatten() == Some(focus);
        if above.is_empty() && !project_lead {
            return None;
        }
        let current_name = self
            .header
            .as_ref()
            .and_then(|h| h.read(cx).shown().map(|m| m.name.clone()));

        let mut bar = div()
            .debug_selector(|| "team-breadcrumbs".into())
            .flex_none()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(4.))
            .px(px(16.))
            .py(px(10.))
            .text_size(px(theme::SMALL))
            .text_color(theme::dim());

        if project_lead {
            bar = bar.child(
                widgets::clickable(("crumb", 0usize))
                    .debug_selector(|| "crumb-0".into())
                    .px(px(7.))
                    .py(px(3.))
                    .rounded(px(6.))
                    .on_click(cx.listener(|this, _, _, cx| this.open(None, cx)))
                    .child("Team"),
            );
        }
        for (i, (agent, name)) in above.into_iter().enumerate() {
            if i > 0 {
                bar = bar.child("\u{203a}");
            }
            let target = (i > 0).then_some(agent);
            bar = bar.child(
                widgets::clickable(("crumb", i))
                    .debug_selector(move || format!("crumb-{i}"))
                    .px(px(7.))
                    .py(px(3.))
                    .rounded(px(6.))
                    .on_click(cx.listener(move |this, _, _, cx| this.open(target, cx)))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .child(name),
            );
        }

        if let Some(name) = current_name {
            bar = bar.child("\u{203a}").child(
                div()
                    .px(px(6.))
                    .py(px(3.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text())
                    .child(select::label(name)),
            );
        }

        Some(bar.into_any_element())
    }

    fn team_table(&self, cx: &mut Context<Self>) -> AnyElement {
        let (rows, more) = self
            .state(cx, |project| {
                let (rows, more) = x100_client::team_view::hierarchy(project, self.idle_expanded);
                let rows = rows
                    .into_iter()
                    .filter_map(|row| {
                        let agent = project.agent(row.agent)?;
                        Some((row, x100_client::words::agent_state(&agent.state)))
                    })
                    .collect::<Vec<_>>();
                (rows, more)
            })
            .unwrap_or_default();
        div()
            .id("team-table")
            .debug_selector(|| "team-table".into())
            .flex_1()
            .overflow_y_scroll()
            .children(rows.into_iter().map(|(row, status)| {
                let name = row.name.clone();
                let selector =
                    format!("{}-label-{name}", if row.idle { "idle" } else { "working" });
                let run = row.run;
                let agent = row.agent;
                let continues = row.continues.map(|from| format!("continues {from}"));
                widgets::clickable(format!("run-{run}"))
                    .debug_selector(move || format!("agent-{name}"))
                    .w_full()
                    .pl(px(12. + row.depth as f32 * 18.))
                    .py(px(5.))
                    .flex()
                    .gap(px(10.))
                    .when(row.idle, |d| d.text_color(theme::dim()))
                    .child(
                        div()
                            .debug_selector(move || format!("run-{run}"))
                            .font_weight(FontWeight::MEDIUM)
                            .child(row.title.clone()),
                    )
                    .child(
                        div()
                            .debug_selector(move || selector.clone())
                            .child(row.name),
                    )
                    .child(status)
                    .children(continues.map(|text| {
                        div()
                            .debug_selector(move || format!("continues-{run}"))
                            .text_color(theme::dim())
                            .child(text)
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| this.open(Some(agent), cx)),
                    )
            }))
            .when(more, |d| {
                d.child(
                    widgets::clickable("idle-agents")
                        .debug_selector(|| "idle-agents".into())
                        .px(px(12.))
                        .py(px(5.))
                        .child(if self.idle_expanded {
                            "Show fewer"
                        } else {
                            "…"
                        })
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.idle_expanded = !this.idle_expanded;
                                cx.notify();
                            }),
                        ),
                )
            })
            .into_any_element()
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        let Some(agent) = self.focus else { return };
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
                if this.focus == Some(agent) {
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

    fn detail(&self, cx: &mut Context<Self>) -> AnyElement {
        let pane = self.reflection.as_ref().and_then(|r| r.read(cx).pane);
        let task = self.focus.and_then(|id| {
            self.state(cx, |p| {
                let task = p.current_task(id)?;
                Some((task.task.id, task.task.title.clone()))
            })
            .flatten()
        });
        let task_id = task.as_ref().map(|(id, _)| *id);
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .when(self.drilled(), |d| d.children(self.header.clone()))
                    .child(div().flex_1())
                    .children(crate::reflection::Pane::ALL.map(|(kind, name, glyph)| {
                        widgets::round_button(name, glyph)
                            .debug_selector(move || format!("pane-{name}"))
                            .tooltip(move |_, cx| cx.new(|_| widgets::HoverTip(name.into())).into())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(r) = &this.reflection {
                                    r.update(cx, |r, cx| {
                                        r.pane = (r.pane != Some(kind)).then_some(kind);
                                        cx.notify();
                                    });
                                }
                                cx.notify();
                            }))
                    })),
            )
            .children(task.map(|(id, title)| {
                widgets::clickable("current-task")
                    .debug_selector(|| "current-task".into())
                    .px(px(16.))
                    .py(px(6.))
                    .child(title)
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(id)))
            }))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .when(self.drilled(), |d| d.children(self.threads.clone()))
                            .when(!self.drilled(), |d| d.child(self.team_table(cx))),
                    )
                    .when(pane.is_some(), |d| {
                        d.child(
                            div()
                                .id("agent-pane")
                                .debug_selector(|| "agent-pane".into())
                                .w(px(320.))
                                .p(px(12.))
                                .overflow_y_scroll()
                                .children(self.reflection.clone()),
                        )
                    }),
            )
            .when(self.drilled(), |d| {
                d.children(task_id.map(|id| {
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
                    "Send",
                    cx.listener(|this, _, _, cx| this.send(cx)),
                ))
            })
            .into_any_element()
    }
}

impl gpui::EventEmitter<x100_core::id::TaskId> for TeamView {}

impl Render for TeamView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let crumbs = self.breadcrumbs(cx);
        let body = self.detail(cx);
        div()
            .id("team")
            .size_full()
            .flex()
            .flex_col()
            .children(crumbs)
            .child(div().flex_1().min_h_0().child(body))
    }
}
