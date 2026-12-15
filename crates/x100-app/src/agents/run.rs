use std::collections::HashMap;

use crate::zoom::px;
use gpui::{Context, Entity, EventEmitter, Focusable, Subscription, Window, div, prelude::*};
use x100_client::Change;
use x100_core::fold::{ProjectPart, ProjectState};
use x100_core::id::{AgentId, ProjectId, TaskId};
use x100_core::thread::ThreadKey;

use super::{Dismiss, Host, ThreadPane};
use crate::input::{InputEvent, TextInput};
use crate::notice::{self, Outcome};
use crate::session::{Session, SessionEvent};
use crate::tabs::Open;
use crate::widgets;

#[derive(Default)]
pub struct Drafts(HashMap<AgentId, String>);

impl Drafts {
    pub fn of(&self, agent: AgentId) -> &str {
        self.0.get(&agent).map_or("", String::as_str)
    }

    fn keep(&mut self, agent: AgentId, text: String, cx: &mut Context<Self>) {
        if self.of(agent) == text {
            return;
        }
        if text.is_empty() {
            self.0.remove(&agent);
        } else {
            self.0.insert(agent, text);
        }
        cx.notify();
    }
}

pub struct RunView {
    session: Entity<Session>,
    project: ProjectId,
    agent: AgentId,
    pane: Entity<ThreadPane>,
    drafts: Entity<Drafts>,
    input: Entity<TextInput>,
    sending: Option<Outcome>,
    task_target: Option<TaskId>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Open> for RunView {}
impl EventEmitter<Dismiss> for RunView {}

impl RunView {
    pub fn new(
        session: Entity<Session>,
        project: ProjectId,
        key: ThreadKey,
        host: Host,
        drafts: Entity<Drafts>,
        cx: &mut Context<Self>,
    ) -> Self {
        let agent = key.agent;
        let pane = cx.new(|cx| ThreadPane::run(session.clone(), project, key, host, cx));
        let input = cx.new(|cx| {
            let mut input = TextInput::new("Message this agent", true, cx);
            let draft = drafts.read(cx).of(agent).to_owned();
            input.set_text(draft, cx);
            input
        });
        let subscriptions = vec![
            cx.subscribe(&pane, |_, _, open: &Open, cx| cx.emit(open.clone())),
            cx.subscribe(&pane, |_, _, _: &Dismiss, cx| cx.emit(Dismiss)),
            cx.subscribe(&input, move |this, input, event, cx| match event {
                InputEvent::Submit => this.send(cx),
                InputEvent::Changed => {
                    let text = input.read(cx).text().to_owned();
                    this.drafts.update(cx, |d, cx| d.keep(agent, text, cx));
                }
                InputEvent::Blur => {}
            }),
            cx.observe(&drafts, move |this, drafts, cx| {
                let text = drafts.read(cx).of(agent).to_owned();
                if this.input.read(cx).text() != text {
                    this.input.update(cx, |i, cx| i.set_text(text, cx));
                }
            }),
            cx.subscribe(&session, |this, _, event, cx| {
                if let SessionEvent::Changed(change) = event {
                    this.changed(change, cx);
                }
            }),
        ];
        Self {
            session,
            project,
            agent,
            pane,
            drafts,
            input,
            sending: None,
            task_target: None,
            _subscriptions: subscriptions,
        }
    }

    pub fn pane(&self) -> &Entity<ThreadPane> {
        &self.pane
    }

    pub fn agent(&self) -> AgentId {
        self.agent
    }

    pub fn draft(&self, cx: &gpui::App) -> String {
        self.input.read(cx).text().to_owned()
    }

    pub fn has_focus(&self, window: &Window, cx: &gpui::App) -> bool {
        self.input.focus_handle(cx).is_focused(window)
    }

    pub fn is_writing(&self, window: &Window, cx: &gpui::App) -> bool {
        self.has_focus(window, cx) && !self.draft(cx).is_empty()
    }

    pub fn task_target(&self) -> Option<TaskId> {
        self.task_target
    }

    pub fn aim_at_task(&mut self, task: Option<TaskId>, cx: &mut Context<Self>) {
        self.task_target = task;
        cx.notify();
    }

    fn current_task(&self, cx: &gpui::App) -> Option<TaskId> {
        let current = |p: &ProjectState| p.current_task(self.agent).map(|r| r.task.id);
        self.session
            .read(cx)
            .project(self.project, |p, _| current(p))
            .flatten()
    }

    fn changed(&mut self, change: &Change, cx: &mut Context<Self>) {
        let ours = match change {
            Change::Project { project, changes } => {
                *project == self.project && changes.parts.contains(&ProjectPart::Team)
            }
            Change::Reset => true,
            _ => false,
        };
        if !ours {
            return;
        }
        let current = self.current_task(cx);
        self.task_target = self.task_target.filter(|t| Some(*t) == current);
        cx.notify();
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        let body = self.draft(cx);
        if body.trim().is_empty() || self.sending == Some(Outcome::Working) {
            return;
        }
        let (project, agent) = (self.project, self.agent);
        let client = self.session.read(cx).client().clone();
        let current = self.current_task(cx);
        self.task_target = self.task_target.filter(|t| Some(*t) == current);
        let target = self.task_target;
        let sent = body.clone();
        let drafts = self.drafts.clone();
        self.sending = Some(Outcome::Working);
        notice::run(
            cx,
            async move {
                let Some(task) = target else {
                    return client.steer(project, agent, body, vec![]).await;
                };
                client
                    .comment(project, x100_core::comment::Target::Task(task), body, None)
                    .await
                    .map(drop)
            },
            move |this, result, cx| {
                if result.is_ok() && drafts.read(cx).of(agent) == sent {
                    drafts.update(cx, |d, cx| d.keep(agent, String::new(), cx));
                }
                this.sending = result.err();
                cx.notify();
            },
        );
        cx.notify();
    }
}

impl Render for RunView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let target = self.current_task(cx).map(|task| {
            widgets::clickable("message-target")
                .debug_selector(|| "message-target".into())
                .px(px(16.))
                .py(px(4.))
                .child(if self.task_target == Some(task) {
                    "To current task \u{25be}"
                } else {
                    "To agent \u{25be}"
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    let next = (this.task_target != Some(task)).then_some(task);
                    this.aim_at_task(next, cx);
                }))
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().child(self.pane.clone()))
            .children(target)
            .child(crate::thread::composer(
                &self.input,
                self.sending.as_ref(),
                "Send",
                cx.listener(|this, _, _, cx| this.send(cx)),
            ))
    }
}
