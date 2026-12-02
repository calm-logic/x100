//! What needs the builder, across every project, in the main area of the window: each item with
//! its project, since when, and what can be done about it from here. Opened from the sidebar's
//! first row, which counts the items and marks the ones that came since it was last open.

use std::collections::HashMap;

use gpui::{Context, Entity, FontWeight, SharedString, Subscription, Window, div, prelude::*, px};
use x100_client::waiting::{self, Item};
use x100_core::action::Decision;
use x100_core::control::StopTarget;
use x100_core::fold::{Act, Key, WaitingKind};
use x100_core::id::ProjectId;
use x100_core::settings::DaemonSetting;
use x100_proto::{
    ResumeProject, SetDaemonSetting, StartWorkAgain, StopEverything, TryHarnessAgain,
};

use crate::notice::{self, Outcome};
use crate::select;
use crate::session::{Session, SessionEvent};
use crate::shell::Shell;
use crate::tabs::Tab;
use crate::{theme, widgets, words};

/// One row as drawn, read from the session's list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NeedsRow {
    pub item: Item,
    pub label: &'static str,
    pub project: String,
    pub title: String,
    /// Under the title: the end of a stuck check's output.
    pub detail: Option<String>,
    pub since: String,
}

pub struct NeedsView {
    session: Entity<Session>,
    shell: gpui::WeakEntity<Shell>,
    outcomes: HashMap<(Option<ProjectId>, Key), Outcome>,
    /// Stopping everything asks for a second click.
    confirm: bool,
    everything: Option<Outcome>,
    _subscription: Subscription,
}

impl NeedsView {
    pub fn new(
        session: Entity<Session>,
        shell: gpui::WeakEntity<Shell>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.subscribe(&session, |_, _, event, cx| {
            if matches!(event, SessionEvent::Needs | SessionEvent::Changed(_)) {
                cx.notify();
            }
        });
        Self {
            session,
            shell,
            outcomes: HashMap::new(),
            confirm: false,
            everything: None,
            _subscription: subscription,
        }
    }

    /// The rows the view draws, oldest first.
    pub fn rows(&self, cx: &gpui::App) -> Vec<NeedsRow> {
        let session = self.session.read(cx);
        session.client().with_state(|s| {
            session
                .needs()
                .iter()
                .map(|item| {
                    let p = item.project.and_then(|p| s.projects.get(&p));
                    NeedsRow {
                        item: item.clone(),
                        label: waiting::label(&item.waiting),
                        project: waiting::place(p),
                        title: waiting::title(p, &s.daemon, &item.waiting),
                        detail: waiting::detail(p, &s.daemon, &item.waiting),
                        since: words::moment(item.waiting.since),
                    }
                })
                .collect()
        })
    }

    fn request<T: 'static>(
        &mut self,
        key: (Option<ProjectId>, Key),
        request: impl std::future::Future<Output = Result<T, x100_client::ClientError>> + 'static,
        cx: &mut Context<Self>,
    ) {
        self.outcomes.insert(key, Outcome::Working);
        cx.notify();
        notice::run(cx, request, move |this, result, cx| {
            match result {
                // The item leaves the list when the state says it is handled.
                Ok(_) => this.outcomes.remove(&key),
                Err(outcome) => this.outcomes.insert(key, outcome),
            };
            cx.notify();
        });
    }

    pub fn act(&mut self, item: &Item, act: Act, cx: &mut Context<Self>) {
        let client = self.session.read(cx).client().clone();
        let key = item.key();
        if let (Act::TryAgain, WaitingKind::Harness { harness, .. }) = (act, &item.waiting.kind) {
            let harness = *harness;
            self.request(
                key,
                async move { client.request(TryHarnessAgain { harness }).await },
                cx,
            );
            return;
        }
        let Some(project) = item.project else {
            return;
        };
        match (act, &item.waiting.kind) {
            (Act::Review, WaitingKind::Merge { task, .. } | WaitingKind::Check { task, .. }) => {
                let task = *task;
                self.session.update(cx, |s, cx| s.select(project, cx));
                if let Some(shell) = self.shell.upgrade() {
                    shell.update(cx, |shell, cx| shell.review(project, task, cx));
                }
            }
            (Act::SendBack, WaitingKind::Merge { task, .. } | WaitingKind::Check { task, .. }) => {
                let task = *task;
                self.request(
                    key,
                    async move { client.send_back(project, task, "").await },
                    cx,
                );
            }
            (Act::CheckAgain, WaitingKind::Check { task, .. }) => {
                let task = *task;
                self.request(
                    key,
                    async move { client.check_again(project, task).await },
                    cx,
                );
            }
            (
                Act::Approve | Act::Deny,
                WaitingKind::Held { action, .. } | WaitingKind::Merge { action, .. },
            ) => {
                let decision = if act == Act::Approve {
                    Decision::Approved
                } else {
                    Decision::Denied
                };
                let action = *action;
                self.request(
                    key,
                    async move { client.decide_action(project, action, decision).await },
                    cx,
                );
            }
            (
                Act::Approve | Act::Cancel,
                WaitingKind::Stuck {
                    why:
                        x100_core::fold::Stuck::GaveUp {
                            task,
                            builders: true,
                            ..
                        },
                    ..
                },
            ) => {
                let task = *task;
                let verdict = if act == Act::Approve {
                    x100_proto::ReportVerdict::Approve
                } else {
                    x100_proto::ReportVerdict::Cancel {
                        reason: "Cancelled by the builder.".into(),
                    }
                };
                self.request(
                    key,
                    async move { client.review_report(project, task, verdict).await },
                    cx,
                );
            }
            (Act::StartAgain, WaitingKind::Stopped { target }) => {
                let target = *target;
                self.request(
                    key,
                    async move { client.request(StartWorkAgain { project, target }).await },
                    cx,
                );
            }
            (Act::RunAfterMerge, _) => self.request(
                key,
                async move { client.request(x100_proto::RunAfterMerge { project }).await },
                cx,
            ),
            (Act::Resume, _) => self.request(
                key,
                async move { client.request(ResumeProject { project }).await },
                cx,
            ),
            (Act::Answer, _) => self.go(project, None, None, cx),
            (Act::RaiseBudget, _) => self.go(project, Some(Tab::Budget), None, cx),
            (Act::LookAtAgent, _) => self.go(project, Some(Tab::Team), item.waiting.agent(), cx),
            _ => {}
        }
    }

    /// Opens the project, on a tab and an agent where one is named.
    fn go(
        &mut self,
        project: ProjectId,
        tab: Option<Tab>,
        agent: Option<x100_core::id::AgentId>,
        cx: &mut Context<Self>,
    ) {
        self.session.update(cx, |s, cx| s.select(project, cx));
        if let Some(shell) = self.shell.upgrade() {
            shell.update(cx, |shell, cx| shell.show(project, tab, agent, cx));
        }
    }

    pub fn stop_everything(&mut self, cx: &mut Context<Self>) {
        if !self.confirm {
            self.confirm = true;
            cx.notify();
            return;
        }
        self.confirm = false;
        self.everything = Some(Outcome::Working);
        let client = self.session.read(cx).client().clone();
        notice::run(
            cx,
            async move { client.request(StopEverything {}).await },
            |this, result, cx| {
                this.everything = result.err();
                cx.notify();
            },
        );
    }

    pub fn set_notifications(&mut self, on: bool, cx: &mut Context<Self>) {
        let client = self.session.read(cx).client().clone();
        notice::run(
            cx,
            async move {
                client
                    .request(SetDaemonSetting {
                        setting: DaemonSetting::DesktopNotifications(on),
                    })
                    .await
            },
            |this, result, cx| {
                this.everything = result.err();
                cx.notify();
            },
        );
    }
}

impl Render for NeedsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.rows(cx);
        let notifications = self
            .session
            .read(cx)
            .client()
            .with_state(|s| s.daemon.settings().desktop_notifications);
        let cards = rows.iter().enumerate().map(|(i, row)| {
            let acts = row.item.waiting.acts().iter().enumerate().map(|(j, act)| {
                let (act, item) = (*act, row.item.clone());
                let id: SharedString = format!("need-{i}-{j}").into();
                let selector = format!(
                    "need-{i}-{}",
                    waiting::act(act).to_lowercase().replace(' ', "-")
                );
                widgets::button(id, waiting::act(act))
                    .debug_selector(move || selector.clone())
                    .when(j == 0, |b| b.bg(theme::selected()).opacity(1.0))
                    .on_click(cx.listener(move |this, _, _, cx| this.act(&item, act, cx)))
            });
            div()
                .debug_selector(move || format!("need-{i}"))
                .flex()
                .flex_col()
                .gap(px(5.))
                .px(px(14.))
                .py(px(10.))
                .rounded(px(12.))
                .bg(theme::raised())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_size(px(theme::TINY))
                        .child(
                            div()
                                .text_color(theme::ask())
                                .font_weight(FontWeight::MEDIUM)
                                .child(select::text(row.label.to_uppercase())),
                        )
                        .child(
                            div()
                                .text_color(theme::muted())
                                .child(select::text(row.project.clone())),
                        )
                        .child(
                            div()
                                .text_color(theme::dim())
                                .child(select::text(format!("since {}", row.since))),
                        ),
                )
                .child(
                    div()
                        .text_size(px(theme::TEXT))
                        .text_color(theme::text())
                        .child(select::text(row.title.clone())),
                )
                .children(row.detail.clone().map(|d| {
                    div()
                        .debug_selector(|| "needs-detail".into())
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(px(8.))
                        .bg(theme::theirs())
                        .font_family(theme::MONO)
                        .text_size(px(theme::TINY))
                        .text_color(theme::muted())
                        .children(
                            d.lines()
                                .map(|l| div().child(select::text(l.to_owned())))
                                .collect::<Vec<_>>(),
                        )
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .children(acts)
                        .children(self.outcomes.get(&row.item.key()).map(notice::line)),
                )
        });
        let stop_label = if self.confirm {
            "Click again to stop every project"
        } else {
            "Stop everything"
        };
        div()
            .id("needs")
            .debug_selector(|| "needs".into())
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(18.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(theme::ROW_TEXT))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("Needs you · {}", rows.len())),
                    )
                    .child(
                        widgets::button(
                            "notifications",
                            if notifications {
                                "Notifications on"
                            } else {
                                "Notifications off"
                            },
                        )
                        .debug_selector(|| "notifications".into())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_notifications(!notifications, cx)
                        })),
                    )
                    .child(
                        widgets::button("stop-everything", stop_label)
                            .debug_selector(|| "stop-everything".into())
                            .text_color(theme::error())
                            .on_click(cx.listener(|this, _, _, cx| this.stop_everything(cx))),
                    ),
            )
            .children(self.everything.as_ref().map(notice::line))
            .children(cards)
            .when(rows.is_empty(), |d| {
                d.child(
                    div()
                        .pt(px(24.))
                        .text_size(px(theme::TEXT))
                        .text_color(theme::dim())
                        .child("Nothing waits for you."),
                )
            })
    }
}

/// What a stop of `target` is called on a button: stopping it, or starting it again.
pub fn stop_label(stopped: bool) -> &'static str {
    if stopped { "Start again" } else { "Stop" }
}

/// Stops `target`, or starts it again when a stop of its own holds it. The effect shows when
/// the state changes.
pub fn stop_or_start<V: 'static>(
    session: &Entity<Session>,
    project: ProjectId,
    target: StopTarget,
    cx: &mut Context<V>,
    done: impl FnOnce(&mut V, Result<(), Outcome>, &mut Context<V>) + 'static,
) {
    let client = session.read(cx).client().clone();
    let stopped = client
        .project(project)
        .is_some_and(|p| p.stops().contains_key(&target));
    notice::run(
        cx,
        async move {
            if stopped {
                client
                    .request(StartWorkAgain { project, target })
                    .await
                    .map(drop)
            } else {
                client
                    .request(x100_proto::StopWork { project, target })
                    .await
                    .map(drop)
            }
        },
        done,
    );
}
