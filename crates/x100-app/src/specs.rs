use crate::zoom::px;
use gpui::{
    Context, Entity, EventEmitter, FontWeight, SharedString, Subscription, Task, Window, div,
    prelude::*,
};
use x100_client::Change;
use x100_client::roadmap;
use x100_core::fold::ProjectPart;
use x100_core::id::{ProjectId, TaskId};
use x100_core::spec::{SpecList, SpecText};
use x100_proto::{ListSpecs, ReadSpec};

use crate::markdown::Markdown;
use crate::select;
use crate::session::{Session, SessionEvent};
use crate::{theme, widgets};

pub struct SpecsView {
    session: Entity<Session>,
    project: ProjectId,
    list: Option<Result<SpecList, String>>,
    open: Option<String>,
    text: Option<Result<SpecText, String>>,
    parsed: Option<(SpecText, Markdown)>,
    _list: Option<Task<()>>,
    _read: Option<Task<()>>,
    _subscription: Subscription,
}

impl EventEmitter<TaskId> for SpecsView {}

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
            open: None,
            text: None,
            parsed: None,
            _list: None,
            _read: None,
            _subscription: subscription,
        };
        view.reload(cx);
        view
    }

    pub fn list(&self) -> Option<&Result<SpecList, String>> {
        self.list.as_ref()
    }

    pub fn shown(&self) -> Option<&Result<SpecText, String>> {
        self.text.as_ref()
    }

    pub fn open_file(&mut self, path: String, cx: &mut Context<Self>) {
        self.open = Some(path);
        self.read(cx);
        cx.notify();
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
                let list = result.map_err(|e| e.to_string());
                if v.open.is_none() {
                    v.open = list
                        .as_ref()
                        .ok()
                        .and_then(|l| l.files.first())
                        .map(|f| f.path.clone());
                }
                v.list = Some(list);
                v.read(cx);
                cx.notify();
            });
        }));
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.open.clone() else {
            return;
        };
        let client = self.session.read(cx).client().clone();
        let project = self.project;
        self._read = Some(cx.spawn(async move |this, cx| {
            let result = client.request(ReadSpec { project, path }).await;
            let _ = this.update(cx, |v, cx| {
                v.text = Some(result.map_err(|e| e.to_string()));
                cx.notify();
            });
        }));
    }

    fn markdown(&mut self, text: &SpecText) -> &Markdown {
        if self.parsed.as_ref().is_none_or(|(was, _)| was != text) {
            self.parsed = Some((text.clone(), Markdown::parse(&text.text)));
        }
        &self.parsed.as_ref().expect("just parsed").1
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
        if list.files.is_empty() {
            column = column.child(
                div()
                    .text_size(px(theme::SMALL))
                    .text_color(theme::dim())
                    .child(select::text(format!(
                        "No Markdown files under {}/ on main yet.",
                        list.dir
                    ))),
            );
        }
        for (fi, f) in list.files.iter().enumerate() {
            let path = f.path.clone();
            let selected = self.open.as_deref() == Some(f.path.as_str());
            column = column.child(
                widgets::clickable_active(("spec-file", fi), selected)
                    .debug_selector(move || format!("spec-file-{fi}"))
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(7.))
                    .when(selected, |d| d.bg(theme::selected()))
                    .text_size(px(theme::SMALL))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text())
                    .on_click(cx.listener(move |this, _, _, cx| this.open_file(path.clone(), cx)))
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
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(task)))
                        .child(select::label(code(&task)))
                });
                column = column.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .pl(px(8. + 12. * f32::from(h.level.saturating_sub(1))))
                        .py(px(2.))
                        .child(
                            div()
                                .flex_1()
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
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(task)))
                        .child(
                            div()
                                .text_color(theme::ask())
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

    fn file(&mut self) -> gpui::AnyElement {
        let text = match (&self.open, &self.text) {
            (Some(path), Some(Ok(text))) if text.path == *path => text.clone(),
            (Some(path), Some(Err(e))) => return note(format!("Could not read {path}: {e}")),
            (Some(path), _) => return note(format!("Reading {path} on main\u{2026}")),
            (None, _) => return note("Choose a file to read it.".into()),
        };
        let id: SharedString = format!("spec-file-{}", text.path).into();
        let body = self.markdown(&text).render(&id);
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(20.))
            .rounded(px(14.))
            .bg(theme::raised())
            .child(
                div()
                    .debug_selector(|| "spec-file-title".into())
                    .text_size(px(theme::SMALL))
                    .text_color(theme::muted())
                    .child(select::text(format!(
                        "{} \u{b7} main at {}",
                        text.path,
                        short(&text.commit.0)
                    ))),
            )
            .child(
                div()
                    .debug_selector(|| "spec-file-body".into())
                    .text_size(px(theme::TEXT))
                    .text_color(theme::body())
                    .child(body),
            )
            .into_any_element()
    }
}

fn short(commit: &str) -> &str {
    &commit[..commit.len().min(8)]
}

fn note(text: String) -> gpui::AnyElement {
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
            return div().size_full().p(px(16.)).child(note(
                "Specs are off in this project. Settings turns them on.".into(),
            ));
        }
        let files = match self.list.clone() {
            Some(Ok(list)) => self.files(&list, cx),
            Some(Err(e)) => note(format!("Could not list the specs: {e}")),
            None => note("Reading the specs on main\u{2026}".into()),
        };
        div()
            .size_full()
            .flex()
            .child(
                div()
                    .id("spec-files")
                    .flex_none()
                    .w(px(320.))
                    .h_full()
                    .overflow_y_scroll()
                    .p(px(16.))
                    .child(files),
            )
            .child(
                div()
                    .id("spec-text")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_y_scroll()
                    .p(px(16.))
                    .child(self.file()),
            )
    }
}
