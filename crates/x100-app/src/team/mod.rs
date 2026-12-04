//! The chief’s team table and each worker’s thread, with a separate pane for agent details.

mod look;
mod raw;
mod row;
mod threads;

use gpui::{
    AnyElement, Context, Entity, Focusable, FontWeight, Subscription, Window, div, prelude::*, px,
};
use x100_client::Change;
use x100_core::fold::{ProjectPart, ProjectState};
use x100_core::id::{AgentId, ProjectId};

pub use look::{LookPicker, LookTab};
pub use raw::{RawShown, RawState};
pub use row::{AgentHeader, AgentModel, RowEvent};
pub use threads::{ItemShown, ThreadPane};

use crate::reflection::Reflection;
use crate::select;
use crate::session::{Session, SessionEvent};
use crate::{face, theme, widgets};

pub struct TeamView {
    session: Entity<Session>,
    project: ProjectId,
    /// The agent the view is focused on; `None` is the chief.
    focus: Option<AgentId>,
    header: Option<Entity<AgentHeader>>,
    threads: Option<Entity<ThreadPane>>,
    _threads_observer: Option<Subscription>,
    /// The Memory, Skills and Events pane.
    reflection: Option<Entity<Reflection>>,
    input: Entity<crate::input::TextInput>,
    sending: Option<crate::notice::Outcome>,
    task_target: Option<x100_core::id::TaskId>,
    idle_expanded: bool,
    /// The popover that changes the focused agent's look, while it is open.
    picker: Option<(Entity<LookPicker>, Subscription)>,
    /// Pending request from clicking the focused agent's face to open the look picker on next render.
    want_picker: bool,
    _subscriptions: Vec<Subscription>,
    /// The header's: one at a time, replaced with the header when another agent is opened.
    _header_subscription: Option<Subscription>,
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
            picker: None,
            want_picker: false,
            _subscriptions: vec![subscription, submit],
            _header_subscription: None,
        };
        view.relist(cx);
        view
    }

    /// The agent the view is focused on, or `None` for the chief.
    pub fn focus(&self) -> Option<AgentId> {
        self.focus
    }

    /// The agent the view is focused on, as its header shows it.
    pub fn header(&self) -> Option<Entity<AgentHeader>> {
        self.header.clone()
    }

    /// What is typed in the composer and not yet sent.
    pub fn draft(&self, cx: &gpui::App) -> String {
        self.input.read(cx).text().to_owned()
    }

    /// The task the composer is pointed at, `None` while it writes to the agent.
    pub fn task_target(&self) -> Option<x100_core::id::TaskId> {
        self.task_target
    }

    /// Points the composer at a task, or back at the agent.
    pub fn aim_at_task(&mut self, task: Option<x100_core::id::TaskId>, cx: &mut Context<Self>) {
        self.task_target = task;
        cx.notify();
    }

    /// Whether the view is focused on an agent below the chief (so parent breadcrumbs are shown).
    pub fn drilled(&self) -> bool {
        self.focus.is_some()
    }

    pub fn threads(&self) -> Option<Entity<ThreadPane>> {
        self.threads.clone()
    }

    pub fn reflection(&self) -> Option<Entity<Reflection>> {
        self.reflection.clone()
    }

    pub fn picker(&self) -> Option<Entity<LookPicker>> {
        self.picker.as_ref().map(|(p, _)| p.clone())
    }

    /// Opens the popover that changes the focused agent's look, anchored to its face, and gives it
    /// the keyboard so Escape closes it. A retired agent's look no longer changes.
    pub fn pick_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(header) = &self.header else { return };
        let (agent, retired) = {
            let h = header.read(cx);
            (h.agent(), h.shown().is_none_or(|m| m.retired))
        };
        if retired {
            return;
        }
        let picker = cx.new(|cx| LookPicker::new(self.session.clone(), self.project, agent, cx));
        let closed = cx.subscribe(&picker, |this, _, _: &gpui::DismissEvent, cx| {
            this.picker = None;
            cx.notify();
        });
        window.focus(&picker.focus_handle(cx), cx);
        self.picker = Some((picker, closed));
        cx.notify();
    }

    /// Opens an agent, or the chief for `None`.
    pub fn open(&mut self, agent: Option<AgentId>, cx: &mut Context<Self>) {
        let ceo = self.state(cx, |s| s.project().map(|p| p.ceo)).flatten();
        // Normalise focusing the chief back to `None` so breadcrumbs never show above the chief.
        let normalized = agent.filter(|a| Some(*a) != ceo);
        self.focus_on(normalized, cx);
    }

    /// Opens an agent on its thread, the chief too: the page a link to one of the chief's runs
    /// lands on. The chief's table is one crumb away.
    pub fn open_thread(&mut self, agent: AgentId, cx: &mut Context<Self>) {
        self.focus_on(Some(agent), cx);
    }

    fn focus_on(&mut self, normalized: Option<AgentId>, cx: &mut Context<Self>) {
        self.picker = None;
        self.want_picker = false;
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
            focus.or_else(|| self.state(cx, |p| p.project().map(|pr| pr.ceo)).flatten())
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
            let header = cx.new(|cx| AgentHeader::new(session.clone(), project, agent, cx));
            self._header_subscription =
                Some(cx.subscribe(&header, |this, _, event, cx| match event {
                    RowEvent::PickLook => {
                        this.want_picker = true;
                        cx.notify();
                    }
                }));
            self.header = Some(header);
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
            // Harness and machine names, or everything after a new snapshot.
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
                .state(cx, |p| p.row(agent)?.task.map(|r| r.task.id))
                .flatten();
            if self.task_target.is_some_and(|t| Some(t) != current) {
                self.task_target = None;
            }
        }
        self.relist(cx);
        cx.notify();
    }

    /// Breadcrumb bar at the top when focused on any sub-worker: parent agents from chief down
    /// to the focused agent's direct parent, each clickable to transition focus.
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
                        Some((a, r.role.clone(), r.appearance))
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let chief = self.state(cx, |p| p.project().map(|pr| pr.ceo)).flatten() == Some(focus);
        if above.is_empty() && !chief {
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

        if chief {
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
        for (i, (agent, role, look)) in above.into_iter().enumerate() {
            if i > 0 {
                bar = bar.child("\u{203a}");
            }
            // Chief is index 0, so clicking it opens the root (`None`).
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
                    .child(face::face(14., look))
                    .child(role),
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
                        Some((
                            row,
                            agent.role.clone(),
                            agent.appearance,
                            x100_client::words::agent_state(&agent.state),
                        ))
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
            .children(rows.into_iter().map(|(row, name, look, status)| {
                let label = name.clone();
                let selector = format!("{}-label-{name}", if row.idle { "idle" } else { "working" });
                widgets::clickable(format!("agent-{}", row.agent))
                    .debug_selector(move || format!("agent-{name}"))
                    .w_full()
                    .pl(px(12. + row.depth as f32 * 18.))
                    .py(px(5.))
                    .flex()
                    .gap(px(10.))
                    .when(row.idle, |d| d.text_color(theme::dim()))
                    .child(face::face(18., look))
                    .child(
                        div()
                            .debug_selector(move || selector.clone())
                            .child(label),
                    )
                    .child(status)
                    .on_click(cx.listener(move |this, _, _, cx| this.open(Some(row.agent), cx)))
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
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.idle_expanded = !this.idle_expanded;
                            cx.notify();
                        })),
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
        // A task the box was pointed at that the agent has moved off is no longer where the
        // message goes: the box shows "To agent" then, and the message is steering.
        let current = self
            .state(cx, |p| p.row(agent)?.task.map(|r| r.task.id))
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
                let task = p.row(id)?.task?;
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
                    .when(!self.drilled(), |d| {
                        d.children(self.header.as_ref().and_then(|h| h.read(cx).shown()).map(
                            |chief| {
                                widgets::clickable("chief-look")
                                    .debug_selector(|| "head".into())
                                    .child(face::face(24., chief.look))
                                    .on_click(
                                        cx.listener(|this, _, window, cx| {
                                            this.pick_look(window, cx)
                                        }),
                                    )
                            },
                        ))
                    })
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
            .children(self.picker.as_ref().map(|(p, _)| p.clone()))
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.want_picker {
            self.want_picker = false;
            self.pick_look(window, cx);
        }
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
