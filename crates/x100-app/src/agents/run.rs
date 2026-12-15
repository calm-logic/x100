use std::collections::HashMap;

use crate::zoom::px;
use gpui::{
    Context, Entity, EventEmitter, Focusable, Role, SharedString, Subscription, Window, div,
    prelude::*,
};
use x100_client::Change;
use x100_core::fold::ProjectPart;
use x100_core::id::{AgentId, ProjectId, RunId, TaskId};
use x100_core::thread::ThreadKey;

use super::{Dismiss, Host, ThreadPane};
use crate::chat::icons::drawn;
use crate::input::{InputEvent, TextInput};
use crate::notice::{self, Outcome};
use crate::session::{Session, SessionEvent};
use crate::tabs::Open;
use crate::{theme, widgets};

#[derive(Default)]
pub struct Drafts(HashMap<RunId, Draft>);

#[derive(Default)]
struct Draft {
    text: String,
    target: Option<TaskId>,
    revision: u64,
    sending: Option<Outcome>,
}

impl Drafts {
    fn edit(&mut self, run: RunId, cx: &mut Context<Self>, edit: impl FnOnce(&mut Draft)) {
        let draft = self.0.get_mut(&run).expect("an open run's draft");
        edit(draft);
        draft.revision += 1;
        cx.notify();
    }
}

pub struct RunView {
    session: Entity<Session>,
    project: ProjectId,
    key: ThreadKey,
    pane: Entity<ThreadPane>,
    drafts: Entity<Drafts>,
    input: Entity<TextInput>,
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
        let run = key.run;
        let pane = cx.new(|cx| ThreadPane::run(session.clone(), project, key.clone(), host, cx));
        drafts.update(cx, |drafts, _| {
            drafts.0.entry(run).or_default();
        });
        let input = cx.new(|cx| {
            let mut input = TextInput::new("Write a message", true, cx);
            let draft = drafts.read(cx).0[&run].text.clone();
            input.set_text(draft, cx);
            input
        });
        let subscriptions = vec![
            cx.subscribe(&pane, |_, _, open: &Open, cx| cx.emit(open.clone())),
            cx.subscribe(&pane, |_, _, _: &Dismiss, cx| cx.emit(Dismiss)),
            cx.subscribe(&input, move |this, input, event, cx| match event {
                InputEvent::Submit => this.send(cx),
                InputEvent::Changed => {
                    let input = input.read(cx);
                    if !input.is_composing() {
                        let text = input.text().to_owned();
                        this.drafts.update(cx, |d, cx| {
                            d.edit(run, cx, |draft| draft.text = text);
                        });
                    }
                }
                InputEvent::Blur => {}
            }),
            cx.observe(&input, move |this, input, cx| {
                if input.read(cx).is_composing() {
                    this.drafts.update(cx, |drafts, _| {
                        drafts.0.get_mut(&run).unwrap().revision += 1;
                    });
                }
            }),
            cx.observe(&drafts, move |this, drafts, cx| {
                let text = &drafts.read(cx).0[&run].text;
                let input = this.input.read(cx);
                if !input.is_composing() && input.text() != text {
                    let text = text.clone();
                    this.input.update(cx, |i, cx| i.set_text(text, cx));
                }
                cx.notify();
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
            key,
            pane,
            drafts,
            input,
            _subscriptions: subscriptions,
        }
    }

    pub fn pane(&self) -> &Entity<ThreadPane> {
        &self.pane
    }

    pub fn agent(&self) -> AgentId {
        self.key.agent
    }

    pub fn draft(&self, cx: &gpui::App) -> String {
        self.input.read(cx).text().to_owned()
    }

    pub fn input(&self) -> &Entity<TextInput> {
        &self.input
    }

    pub fn is_sending(&self, cx: &gpui::App) -> bool {
        self.drafts.read(cx).0[&self.key.run].sending == Some(Outcome::Working)
    }

    pub fn has_focus(&self, window: &Window, cx: &gpui::App) -> bool {
        self.input.focus_handle(cx).is_focused(window)
    }

    pub fn is_writing(&self, window: &Window, cx: &gpui::App) -> bool {
        self.has_focus(window, cx) && !self.draft(cx).is_empty()
    }

    fn is_lead(&self, cx: &gpui::App) -> Option<bool> {
        self.session
            .read(cx)
            .project(self.project, |p, _| {
                p.project().map(|p| p.lead == self.key.agent)
            })
            .flatten()
    }

    fn task(&self, cx: &gpui::App) -> Option<TaskId> {
        self.session
            .read(cx)
            .project(self.project, |p, _| {
                let run = &p.run(self.key.run)?.run;
                let task = run.task?;
                (run.agent == self.key.agent && p.task(task).is_some()).then_some(task)
            })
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
        if ours {
            cx.notify();
        }
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        let run = self.key.run;
        let draft = &self.drafts.read(cx).0[&run];
        if self.input.read(cx).is_composing() || draft.text.trim().is_empty() || self.is_sending(cx)
        {
            return;
        }
        let task = self.task(cx);
        let target = match self.is_lead(cx) {
            Some(true) if task.is_some() => task,
            Some(false) => draft.target,
            _ => return,
        };
        if target.is_some() && target != task {
            return;
        }
        let revision = draft.revision;
        let body = draft.text.clone();
        let (project, agent) = (self.project, self.key.agent);
        let client = self.session.read(cx).client().clone();
        self.drafts.update(cx, |drafts, cx| {
            drafts.0.get_mut(&run).unwrap().sending = Some(Outcome::Working);
            cx.notify();
            notice::run(
                cx,
                async move {
                    match target {
                        Some(task) => client
                            .comment(project, x100_core::comment::Target::Task(task), body, None)
                            .await
                            .map(drop),
                        None => client.steer(project, agent, body, vec![]).await,
                    }
                },
                move |drafts, result, cx| {
                    let draft = drafts.0.get_mut(&run).unwrap();
                    if result.is_ok() && draft.revision == revision {
                        draft.text.clear();
                    }
                    draft.sending = result.err();
                    cx.notify();
                },
            );
        });
    }
}

impl Render for RunView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let run = self.key.run;
        let draft = &self.drafts.read(cx).0[&run];
        let sending = draft.sending.clone();
        let task_target = draft.target;
        let lead = self.is_lead(cx);
        let task = self.task(cx);
        let target = if lead == Some(false) {
            task_target.or(task)
        } else {
            None
        };
        let target = target.map(|task| {
            let (agent, title) = self
                .session
                .read(cx)
                .project(self.project, |p, _| {
                    (
                        p.name_of(self.key.agent),
                        p.task(task).map(|t| t.task.title.clone()),
                    )
                })
                .unwrap_or_else(|| ("the agent".into(), None));
            let title = title.unwrap_or_else(|| task.to_string());
            let (label, tip) = if task_target == Some(task) {
                (
                    "Task",
                    format!("Post on the task “{title}”. Click to switch to agent {agent}."),
                )
            } else {
                (
                    "Agent",
                    format!("Send to agent {agent}. Click to switch to the task “{title}”."),
                )
            };
            let tip = SharedString::from(tip);
            widgets::reachable(widgets::clickable("message-target"))
                .debug_selector(|| "message-target".into())
                .role(Role::Button)
                .aria_label(tip.clone())
                .tooltip(move |_, cx| cx.new(|_| widgets::HoverTip(tip.clone())).into())
                .self_start()
                .flex()
                .items_center()
                .gap(px(4.))
                .ml(px(14.))
                .px(px(5.))
                .py(px(3.))
                .text_size(px(theme::SMALL))
                .child(label)
                .child(drawn(SWITCH, 12.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.drafts.update(cx, |d, cx| {
                        d.edit(run, cx, |draft| {
                            draft.target = (draft.target != Some(task)).then_some(task);
                        });
                    });
                }))
        });
        let focus_lead = (lead == Some(true)).then(|| {
            div().px(px(14.)).py(px(6.)).child(
                widgets::reachable(widgets::icon_button(
                    "focus-lead-composer",
                    "Focus the Lead chat composer",
                    false,
                ))
                .debug_selector(|| "focus-lead-composer".into())
                .on_click(cx.listener(|this, _, _, cx| {
                    let project = this.project;
                    this.session
                        .update(cx, |_, cx| cx.emit(SessionEvent::FocusLead(project)));
                }))
                .child(drawn(CHAT, 16.)),
            )
        });
        let composer = match (lead, task) {
            (Some(true), Some(_)) => Some("Comment on task"),
            (Some(false), _) if task_target.is_some() => Some("Comment on this run's task"),
            (Some(false), _) => Some("Send to agent"),
            _ => None,
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().child(self.pane.clone()))
            .children(focus_lead)
            .children(target)
            .children(composer.map(|label| {
                crate::thread::composer(
                    &self.input,
                    sending.as_ref(),
                    label,
                    cx.listener(|this, _, _, cx| this.send(cx)),
                )
            }))
    }
}

const SWITCH: &str = r#"<path d="M4 8h16m-4-4 4 4-4 4M20 16H4m4-4-4 4 4 4"/>"#;

const CHAT: &str = r#"<path d="M3 4h18v12H9l-5 4v-4H3zM7 9h10m-10 4h7"/>"#;
