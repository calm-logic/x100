//! Settings, Paths given to the agents (R16): each file or folder of the builder's the project's
//! sandboxes show, how it was given and when, and Take back.

use std::path::PathBuf;

use gpui::{AnyElement, Context, Entity, SharedString, Subscription, Window, div, prelude::*};
use x100_client::{Change, wording};
use x100_core::fold::ProjectPart;
use x100_core::id::ProjectId;

use crate::notice::{self, Outcome};
use crate::session::{Session, SessionEvent};
use crate::settings::ui;
use crate::theme;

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
        let mut rows: Vec<AnyElement> = self
            .lines
            .iter()
            .enumerate()
            .map(|(i, line)| {
                let path = line.path.clone();
                ui::row(
                    ("help-grant", i),
                    line.path.display().to_string(),
                    Some(SharedString::from(line.detail.clone())),
                    ui::button(("take-back", i), "Take back")
                        .debug_selector(move || format!("take-back-{i}"))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.take_back(path.clone(), cx)),
                        ),
                )
                .into_any_element()
            })
            .collect();
        if rows.is_empty() {
            rows.push(
                ui::row(
                    "help-grants-empty",
                    "Granted paths",
                    Some(SharedString::from(
                        "Name a file or folder with @ in a message to grant it, or approve an \
                         agent's request for one.",
                    )),
                    ui::value_text("None", theme::dim()),
                )
                .into_any_element(),
            );
        }
        div()
            .debug_selector(|| "paths-given".into())
            .flex()
            .flex_col()
            .child(ui::section_heading(
                "paths-given",
                "Paths given to agents",
                Some(SharedString::from(
                    "External files or folders mounted into this project's sandboxes. Taking a \
                     path back removes it from every sandbox.",
                )),
                None,
            ))
            .child(ui::card(rows))
            .children(
                self.outcome
                    .as_ref()
                    .map(|o| div().pt(crate::theme::px(4.)).child(notice::line(o))),
            )
    }
}
