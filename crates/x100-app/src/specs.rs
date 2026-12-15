use crate::zoom::px;
use gpui::{
    Context, Entity, EventEmitter, FontWeight, Subscription, Task, Window, div, prelude::*,
};
use x100_client::Change;
use x100_client::roadmap;
use x100_core::fold::ProjectPart;
use x100_core::id::{ProjectId, TaskId};
use x100_core::spec::SpecList;
use x100_proto::ListSpecs;

use crate::select;
use crate::session::{Session, SessionEvent};
use crate::tabs::Open;
use crate::{theme, widgets};

pub struct SpecsView {
    session: Entity<Session>,
    project: ProjectId,
    list: Option<Result<SpecList, String>>,
    _list: Option<Task<()>>,
    _subscription: Subscription,
}

impl EventEmitter<Open> for SpecsView {}

impl SpecsView {
    pub fn new(session: Entity<Session>, project: ProjectId, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| {
            let ours = match event {
                SessionEvent::Changed(Change::Project { project, changes }) => {
                    *project == this.project
                        && changes
                            .parts
                            .iter()
                            .any(|p| matches!(p, ProjectPart::Specs | ProjectPart::Tasks))
                }
                SessionEvent::Changed(Change::Reset) => true,
                _ => false,
            };
            if ours {
                this.reload(cx);
            }
        });
        let mut view = Self {
            session,
            project,
            list: None,
            _list: None,
            _subscription: subscription,
        };
        view.reload(cx);
        view
    }

    pub fn list(&self) -> Option<&Result<SpecList, String>> {
        self.list.as_ref()
    }

    fn on(&self, cx: &Context<Self>) -> bool {
        self.session
            .read(cx)
            .project(self.project, |p, _| {
                p.project().is_some_and(|p| p.settings.specs)
            })
            .unwrap_or(false)
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        if !self.on(cx) {
            return;
        }
        let client = self.session.read(cx).client().clone();
        let project = self.project;
        self._list = Some(cx.spawn(async move |this, cx| {
            let result = client.request(ListSpecs { project }).await;
            let _ = this.update(cx, |v, cx| {
                v.list = Some(result.map_err(|e| e.to_string()));
                cx.notify();
            });
        }));
    }

    fn files(&self, list: &SpecList, cx: &mut Context<Self>) -> gpui::AnyElement {
        let numbers = self
            .session
            .read(cx)
            .project(self.project, |p, _| roadmap::task_numbers(p))
            .unwrap_or_default();
        let code = |t: &TaskId| roadmap::task_code(numbers.get(t).copied().unwrap_or(0));
        let at = list.commit.as_ref().map_or_else(
            || "main has no commit yet".to_owned(),
            |c| format!("main at {}", short(&c.0)),
        );
        let mut column = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .text_size(px(theme::SMALL))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text())
                    .child(select::text(format!("{}/ on {at}", list.dir))),
            )
            .child(
                div()
                    .pb(px(8.))
                    .text_size(px(theme::TINY))
                    .text_color(theme::muted())
                    .child(select::text(
                        "The project lead keeps these files. Edits land through its work like any file.",
                    )),
            );
        for (fi, f) in list.files.iter().enumerate() {
            let path = f.path.clone();
            column = column.child(
                widgets::clickable(("spec-file", fi))
                    .debug_selector(move || format!("spec-file-{fi}"))
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(7.))
                    .text_size(px(theme::SMALL))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::link())
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(Open::Spec {
                            path: path.clone(),
                            heading: None,
                        })
                    }))
                    .child(select::label(f.path.clone())),
            );
            for (hi, h) in f.headings.iter().enumerate() {
                let chips = h.tasks.iter().enumerate().map(|(ti, task)| {
                    let task = *task;
                    widgets::clickable(("spec-task", fi * 10_000 + hi * 100 + ti))
                        .debug_selector(move || format!("spec-task-{fi}-{hi}-{ti}"))
                        .flex_none()
                        .px(px(6.))
                        .py(px(1.))
                        .rounded_full()
                        .bg(theme::raised())
                        .text_size(px(theme::TINY))
                        .text_color(theme::link())
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.stop_propagation();
                            cx.emit(Open::Task(task));
                        }))
                        .child(select::label(code(&task)))
                });
                let heading = Open::Spec {
                    path: f.path.clone(),
                    heading: Some(h.anchor.clone()),
                };
                column = column.child(
                    widgets::clickable(("spec-heading", fi * 10_000 + hi))
                        .debug_selector(move || format!("spec-heading-{fi}-{hi}"))
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(heading.clone())))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .pl(px(8. + 12. * f32::from(h.level.saturating_sub(1))))
                        .py(px(2.))
                        .child(
                            div()
                                .min_w_0()
                                .text_size(px(theme::SMALL))
                                .text_color(theme::body())
                                .child(select::label(h.text.clone())),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(theme::TINY))
                                .text_color(theme::dim())
                                .child(select::label(format!("#{}", h.anchor))),
                        )
                        .children(chips),
                );
            }
        }
        if !list.missing.is_empty() {
            column = column.child(
                div()
                    .pt(px(12.))
                    .text_size(px(theme::TINY))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::dim())
                    .child("LINKS MAIN DOES NOT HAVE"),
            );
            for (mi, m) in list.missing.iter().enumerate() {
                let task = m.task;
                column = column.child(
                    widgets::clickable(("spec-missing", mi))
                        .debug_selector(move || format!("spec-missing-{mi}"))
                        .flex()
                        .gap(px(6.))
                        .px(px(8.))
                        .py(px(3.))
                        .rounded(px(7.))
                        .text_size(px(theme::SMALL))
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(Open::Task(task))))
                        .child(
                            div()
                                .text_color(theme::link())
                                .child(select::label(code(&task))),
                        )
                        .child(
                            div()
                                .text_color(theme::body())
                                .child(select::label(m.link.to_string())),
                        ),
                );
            }
        }
        column.into_any_element()
    }
}

pub(crate) fn short(commit: &str) -> &str {
    &commit[..commit.len().min(8)]
}

pub(crate) fn note(text: String) -> gpui::AnyElement {
    div()
        .p(px(8.))
        .text_size(px(theme::TEXT))
        .text_color(theme::dim())
        .child(select::text(text))
        .into_any_element()
}

impl Render for SpecsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.on(cx) {
            return div()
                .size_full()
                .p(px(16.))
                .child(note(
                    "Specs are off in this project. Settings turns them on.".into(),
                ))
                .into_any_element();
        }
        let files = match self.list.clone() {
            Some(Ok(list)) => self.files(&list, cx),
            Some(Err(e)) => note(format!("Could not list the specs: {e}")),
            None => note("Reading the specs on main\u{2026}".into()),
        };
        div()
            .id("spec-files")
            .debug_selector(|| "spec-files".into())
            .size_full()
            .overflow_y_scroll()
            .p(px(16.))
            .child(files)
            .into_any_element()
    }
}
