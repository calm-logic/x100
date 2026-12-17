use gpui::{AnyElement, App, Context, FontWeight, div, prelude::*};
use x100_client::roadmap::{self, Status, Thread};
use x100_core::comment::Target;
use x100_core::id::TaskId;

use super::{LIST_HEIGHT, ThreadView};
use crate::chat::icons;
use crate::face::{Face, FaceButton};
use crate::tabs::{Open, Tab};
use crate::zoom::px;
use crate::{select, theme, widgets};

pub(super) fn title(t: &Thread) -> gpui::Div {
    div()
        .debug_selector(|| "thread-title".into())
        .text_size(px(theme::ROW_TEXT))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::text())
        .child(select::text(t.title.clone()))
}

impl ThreadView {
    pub(super) fn head(&self, t: &Thread, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let task = match &t.on {
            Target::Task(task) => self.task_head(*task, t, cx),
            Target::File(_) => None,
        };
        task.unwrap_or_else(|| {
            let about = div()
                .text_size(px(theme::TINY))
                .text_color(theme::muted())
                .child(select::text(t.about.clone()));
            vec![title(t).into_any_element(), about.into_any_element()]
        })
    }

    fn task_head(
        &self,
        task: TaskId,
        t: &Thread,
        cx: &mut Context<Self>,
    ) -> Option<Vec<AnyElement>> {
        let session = self.session.read(cx);
        let (face, parent, facts) = session.project(self.project, |p, _| {
            let record = p.task(task)?;
            let numbers = roadmap::task_numbers(p);
            let code = |id: TaskId| numbers.get(&id).map(|n| roadmap::task_code(*n));
            let parent = record.task.parent.and_then(|id| {
                let title = &p.task(id)?.task.title;
                Some((id, format!("{} {title}", code(id)?)))
            });
            let status = Status::of(p, record).label();
            let mut facts = vec![("Task", code(task)?), ("State", status.to_owned())];
            facts.extend(record.discarded.clone().map(|why| ("Reason", why)));
            Some((Face::of_task(p, task)?, parent, facts))
        })??;
        let (name, to) = match parent {
            Some((id, name)) => (name, Open::Task(id)),
            None => ("All tasks".into(), Open::Tab(Tab::Tasks)),
        };
        let above = widgets::reachable(widgets::clickable("task-parent"))
            .debug_selector(|| "task-parent".into())
            .flex()
            .items_center()
            .gap(px(4.))
            .min_w_0()
            .text_size(px(theme::TINY))
            .text_color(theme::muted())
            .child(icons::drawn(icons::UP, 11.))
            .child(div().min_w_0().truncate().child(name))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(to.clone())));
        let named = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(FaceButton::new("task-face", face, 16., facts))
            .child(title(t).min_w_0());
        Some(vec![
            div().flex().child(above).into_any_element(),
            named.into_any_element(),
        ])
    }

    pub fn children(&self, cx: &App) -> Vec<TaskId> {
        let Target::Task(on) = self.on else {
            return Vec::new();
        };
        let session = self.session.read(cx);
        let under = session.project(self.project, |p, _| {
            let numbers = roadmap::task_numbers(p);
            let mut under: Vec<_> = p
                .tasks()
                .filter(|t| t.task.parent == Some(on))
                .map(|t| t.task.id)
                .collect();
            under.sort_by_key(|id| numbers.get(id).copied());
            under
        });
        under.unwrap_or_default()
    }

    pub(super) fn child_tasks(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let under = self.children(cx);
        if under.is_empty() {
            return None;
        }
        let toggle = widgets::disclosure(
            "task-children",
            "Child tasks",
            under.len(),
            self.children_open,
        );
        let toggle = widgets::reachable(toggle)
            .debug_selector(|| "task-children".into())
            .on_click(cx.listener(|this, _, _, cx| {
                this.children_open = !this.children_open;
                cx.notify();
            }));
        Some(
            div()
                .flex()
                .flex_col()
                .pt(px(6.))
                .child(toggle)
                .when(self.children_open, |d| {
                    d.child(
                        div()
                            .id("task-child-list")
                            .max_h(px(LIST_HEIGHT))
                            .overflow_y_scroll()
                            .children(self.child_rows(&under, cx)),
                    )
                }),
        )
    }

    fn child_rows(&self, under: &[TaskId], cx: &mut Context<Self>) -> Vec<AnyElement> {
        let session = self.session.read(cx);
        let rows = session.project(self.project, |p, _| {
            let row = |id: &TaskId| {
                let title = p.task(*id)?.task.title.clone();
                Some((*id, title, Face::of_task(p, *id)?))
            };
            under.iter().filter_map(row).collect::<Vec<_>>()
        });
        let rows = rows.unwrap_or_default().into_iter().enumerate();
        rows.map(|(i, (id, title, face))| {
            widgets::reachable(widgets::clickable(("task-child", i)))
                .debug_selector(move || format!("task-child-{i}"))
                .flex()
                .items_center()
                .gap(px(9.))
                .px(px(6.))
                .py(px(5.))
                .rounded(px(6.))
                .text_size(px(theme::SMALL))
                .text_color(theme::text())
                .child(face.draw(15.))
                .child(div().min_w_0().truncate().child(title))
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(Open::Task(id))))
                .into_any_element()
        })
        .collect()
    }
}
