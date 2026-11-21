//! Settings, Paths given to the agents (R16): each file or folder of the builder's the project's
//! sandboxes show, how it was given and when, and Take back, after which no sandbox of the
//! project shows it.

use std::path::PathBuf;

use gpui::{Context, Entity, FontWeight, Subscription, Window, div, prelude::*, px};
use x100_client::{Change, wording};
use x100_core::fold::ProjectPart;
use x100_core::id::ProjectId;

use crate::notice::{self, Outcome};
use crate::session::{Session, SessionEvent};
use crate::{theme, widgets};

/// One grant as the part lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantLine {
    pub path: PathBuf,
    pub detail: String,
}

pub struct AccessPart {
    session: Entity<Session>,
    project: ProjectId,
    lines: Vec<GrantLine>,
    outcome: Option<Outcome>,
    _subscription: Subscription,
}

impl AccessPart {
    pub fn new(session: Entity<Session>, project: ProjectId, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| {
            let ours = match event {
                SessionEvent::Changed(Change::Project { project, changes }) => {
                    *project == this.project && changes.parts.contains(&ProjectPart::Settings)
                }
                SessionEvent::Changed(Change::Reset) => true,
                _ => false,
            };
            if ours {
                this.refresh(cx);
            }
        });
        let mut part = Self {
            session,
            project,
            lines: Vec::new(),
            outcome: None,
            _subscription: subscription,
        };
        part.refresh(cx);
        part
    }

    pub fn lines(&self) -> &[GrantLine] {
        &self.lines
    }

    pub fn outcome(&self) -> Option<&Outcome> {
        self.outcome.as_ref()
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let project = self.project;
        let lines = self
            .session
            .read(cx)
            .client()
            .with_state(|s| {
                let p = s.projects.get(&project)?;
                Some(
                    p.grants()
                        .map(|g| GrantLine {
                            path: g.grant.path.clone(),
                            detail: wording::grant_detail(p, g),
                        })
                        .collect::<Vec<_>>(),
                )
            })
            .unwrap_or_default();
        if lines != self.lines {
            self.lines = lines;
            cx.notify();
        }
    }

    /// Takes the grant of `path` back. The daemon answers once no sandbox shows it.
    pub fn take_back(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let (client, project) = (self.session.read(cx).client().clone(), self.project);
        self.outcome = Some(Outcome::Working);
        cx.notify();
        notice::run(
            cx,
            async move { client.revoke_access(project, path).await },
            |this, result, cx| {
                this.outcome = result.err();
                cx.notify();
            },
        );
    }
}

impl Render for AccessPart {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows: Vec<_> = self
            .lines
            .iter()
            .enumerate()
            .map(|(i, line)| {
                let path = line.path.clone();
                widgets::row(
                    line.path.display().to_string(),
                    Some(line.detail.clone()),
                    widgets::button(("take-back", i), "Take back")
                        .debug_selector(move || format!("take-back-{i}"))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.take_back(path.clone(), cx)),
                        ),
                )
            })
            .collect();
        let empty = rows.is_empty();
        div()
            .debug_selector(|| "paths-given".into())
            .flex()
            .flex_col()
            .pt(px(14.))
            .child(
                div()
                    .text_size(px(theme::SMALL))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Paths given to the agents"),
            )
            .when(empty, |d| {
                d.child(
                    div()
                        .py(px(8.))
                        .text_size(px(theme::TINY))
                        .text_color(theme::muted())
                        .child(
                            "None. Name a file or a folder with @ in a message to give it, or \
                             approve an agent's request for one.",
                        ),
                )
            })
            .children(rows)
            .children(
                self.outcome
                    .as_ref()
                    .map(|o| div().py(px(6.)).child(notice::line(o))),
            )
            .child(div().border_b_1().border_color(theme::line()))
    }
}
