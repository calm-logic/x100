//! The Infra tab: shown only when the project has remote infrastructure (Homebox link or
//! non-local environments). Displays the linked Homebox project and remote environments.

use gpui::{Context, Entity, FontWeight, Subscription, Window, div, prelude::*};
use x100_client::Change;
use x100_core::environment::{Environment, EnvironmentKind};
use x100_core::fold::{ProjectPart, ProjectState};
use x100_core::id::ProjectId;
use x100_core::integration::HomeboxLink;

use crate::session::{Session, SessionEvent};
use crate::{select, theme, widgets};

/// Whether `project` has infrastructure details worth showing in the Infra tab.
pub fn has_infra(p: &ProjectState) -> bool {
    let linked = p.project().is_some_and(|pr| pr.homebox.is_some());
    let remote_env = p
        .environments()
        .any(|e| !matches!(e.kind, EnvironmentKind::Local { .. }));
    linked || remote_env
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct InfraModel {
    homebox: Option<HomeboxLink>,
    environments: Vec<Environment>,
}

impl InfraModel {
    fn read(p: &ProjectState) -> InfraModel {
        InfraModel {
            homebox: p.project().and_then(|pr| pr.homebox.clone()),
            environments: p
                .environments()
                .filter(|e| !matches!(e.kind, EnvironmentKind::Local { .. }))
                .cloned()
                .collect(),
        }
    }
}

pub struct InfraView {
    session: Entity<Session>,
    project: ProjectId,
    model: InfraModel,
    _subscription: Subscription,
}

impl InfraView {
    pub fn new(session: Entity<Session>, project: ProjectId, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| {
            let ours = match event {
                SessionEvent::Changed(Change::Project { project, changes }) => {
                    *project == this.project
                        && (changes.parts.contains(&ProjectPart::Settings)
                            || changes.parts.contains(&ProjectPart::Preview))
                }
                SessionEvent::Changed(Change::Reset) => true,
                _ => false,
            };
            if ours {
                this.refresh(cx);
            }
        });
        let mut view = Self {
            session,
            project,
            model: InfraModel {
                homebox: None,
                environments: Vec::new(),
            },
            _subscription: subscription,
        };
        view.refresh(cx);
        view
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let now = self
            .session
            .read(cx)
            .project(self.project, |p, _| InfraModel::read(p))
            .unwrap_or(InfraModel {
                homebox: None,
                environments: Vec::new(),
            });
        if now != self.model {
            self.model = now;
            cx.notify();
        }
    }
}

impl Render for InfraView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("infra")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(crate::theme::px(14.))
            .p(crate::theme::px(20.))
            .when_some(self.model.homebox.clone(), |d, link| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(crate::theme::px(6.))
                        .p(crate::theme::px(14.))
                        .rounded(crate::theme::px(10.))
                        .bg(theme::raised())
                        .child(
                            div()
                                .text_size(crate::theme::px(theme::TINY))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::dim())
                                .child("HOMEBOX"),
                        )
                        .child(
                            div()
                                .text_size(crate::theme::px(theme::ROW_TEXT))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text())
                                .child(select::text(link.project_name.clone())),
                        )
                        .child(
                            div()
                                .text_size(crate::theme::px(theme::SMALL))
                                .text_color(theme::muted())
                                .child(select::text(format!(
                                    "{} \u{b7} {} \u{b7} {}",
                                    link.repo_full_name, link.environment, link.instance
                                ))),
                        ),
                )
            })
            .when(!self.model.environments.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(crate::theme::px(8.))
                        .child(
                            div()
                                .text_size(crate::theme::px(theme::TINY))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::dim())
                                .child("ENVIRONMENTS"),
                        )
                        .children(self.model.environments.iter().map(|env| {
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(crate::theme::px(10.))
                                .px(crate::theme::px(12.))
                                .py(crate::theme::px(10.))
                                .rounded(crate::theme::px(10.))
                                .bg(theme::raised())
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(crate::theme::px(2.))
                                        .child(
                                            div()
                                                .text_size(crate::theme::px(theme::TEXT))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(theme::text())
                                                .child(select::text(env.name.clone())),
                                        )
                                        .when_some(env.url.clone(), |d, url| {
                                            d.child(
                                                div()
                                                    .text_size(crate::theme::px(theme::SMALL))
                                                    .text_color(theme::muted())
                                                    .child(select::text(url)),
                                            )
                                        }),
                                )
                                .child(widgets::pill(format!("{:?}", env.purpose)))
                        })),
                )
            })
    }
}
