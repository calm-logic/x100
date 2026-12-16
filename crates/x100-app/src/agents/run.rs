use std::collections::HashMap;

use crate::zoom::px;
use gpui::{App, Context, Entity, EventEmitter, Subscription, Window, div, prelude::*};
use x100_client::Change;
use x100_core::fold::ProjectPart;
use x100_core::id::{AgentId, ProjectId, TaskId};
use x100_core::thread::ThreadKey;

use super::ThreadPane;
use crate::chat::Composer;
use crate::chat::icons::drawn;
use crate::input::TextInput;
use crate::session::{Session, SessionEvent};
use crate::tabs::Open;
use crate::widgets;

#[derive(Default)]
pub struct Drafts(HashMap<ThreadKey, Entity<Composer>>);

impl Drafts {
    pub(crate) fn follow(&self, dock: &Entity<crate::dock::Dock>, cx: &mut App) {
        for composer in self.0.values() {
            composer.update(cx, |composer, cx| {
                if composer.has_lead_dock() {
                    composer.follow(dock, cx);
                }
            });
        }
    }
}

pub struct RunView {
    session: Entity<Session>,
    project: ProjectId,
    key: ThreadKey,
    pane: Entity<ThreadPane>,
    composer: Entity<Composer>,
    input: Entity<TextInput>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Open> for RunView {}

impl RunView {
    pub fn new(
        session: Entity<Session>,
        project: ProjectId,
        key: ThreadKey,
        drafts: Entity<Drafts>,
        dock: Option<Entity<crate::dock::Dock>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let pane = cx.new(|cx| ThreadPane::run(session.clone(), project, key.clone(), cx));
        let composer = drafts.update(cx, |drafts, cx| {
            drafts
                .0
                .entry(key.clone())
                .or_insert_with(|| {
                    cx.new(|cx| {
                        let mut composer =
                            Composer::for_run(session.clone(), project, key.clone(), cx);
                        if let Some(dock) = dock {
                            composer.follow(&dock, cx);
                        }
                        composer
                    })
                })
                .clone()
        });
        let input = composer.read(cx).input().clone();
        let subscriptions = vec![
            cx.subscribe(&pane, |_, _, open: &Open, cx| cx.emit(open.clone())),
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
            composer,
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

    pub fn composer(&self) -> &Entity<Composer> {
        &self.composer
    }

    pub fn input(&self) -> &Entity<TextInput> {
        &self.input
    }

    pub fn is_sending(&self, cx: &gpui::App) -> bool {
        self.composer.read(cx).is_sending()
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
}

impl Render for RunView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lead = self.is_lead(cx);
        let focus_lead = (lead == Some(true) && !self.key.is_child()).then(|| {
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
        let show_input = self.key.is_child() || lead == Some(false) || self.task(cx).is_some();
        crate::chat::conversation(
            self.pane.clone(),
            None,
            focus_lead.map(IntoElement::into_any_element),
            show_input.then(|| self.composer.clone()),
            window,
        )
    }
}

const CHAT: &str = r#"<path d="M3 4h18v12H9l-5 4v-4H3zM7 9h10m-10 4h7"/>"#;
