use gpui::{AnyElement, Context, div, prelude::*, uniform_list};
use x100_core::task_search::ALL;

use super::{TasksView, phase, status_hue};
use crate::tabs::Open;
use crate::zoom::px;
use crate::{theme, widgets};

pub(super) fn render(view: &TasksView, cx: &mut Context<TasksView>) -> AnyElement {
    let filter = &view.folding.filter.status;
    let lanes = ALL
        .into_iter()
        .filter(|s| filter.is_empty() || filter.contains(s))
        .map(|status| {
            let ids: Vec<_> = view
                .listed
                .iter()
                .copied()
                .filter(|id| {
                    view.rows[id]
                        .0
                        .read(cx)
                        .shown()
                        .is_some_and(|r| !r.context && phase(r.status) == status)
                })
                .collect();
            let count = ids.len();
            div()
                .w(px(234.))
                .h_full()
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(8.))
                .debug_selector(move || format!("kanban-{}", status.name()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .px(px(4.))
                        .text_size(px(theme::SMALL))
                        .child(widgets::dot(9., status_hue(status)))
                        .child(status.label())
                        .child(div().text_color(theme::muted()).child(count.to_string())),
                )
                .child(
                    uniform_list(
                        ("kanban-lane", status as usize),
                        count,
                        cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                            range
                                .filter_map(|i| {
                                    let id = *ids.get(i)?;
                                    let row = this.rows[&id].0.read(cx).shown()?;
                                    let number = row.number;
                                    let title = row.title.clone();
                                    let code = row.code();
                                    let status = row.status;
                                    let assignees = row
                                        .workers
                                        .iter()
                                        .map(|w| w.name.as_str())
                                        .collect::<Vec<_>>()
                                        .join(", ");
                                    Some(
                                        div().h(px(94.)).pb(px(8.)).child(
                                            widgets::clickable(("kanban-card", number))
                                                .debug_selector(move || {
                                                    format!("kanban-task-{number}")
                                                })
                                                .size_full()
                                                .p(px(10.))
                                                .rounded(px(8.))
                                                .bg(theme::raised())
                                                .flex()
                                                .flex_col()
                                                .gap(px(6.))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .gap(px(6.))
                                                        .items_center()
                                                        .text_color(theme::muted())
                                                        .text_size(px(theme::TINY))
                                                        .child(widgets::dot(
                                                            7.,
                                                            super::status_colour(status),
                                                        ))
                                                        .child(code)
                                                        .child(
                                                            div()
                                                                .min_w_0()
                                                                .whitespace_nowrap()
                                                                .overflow_hidden()
                                                                .text_ellipsis()
                                                                .child(assignees),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(theme::SMALL))
                                                        .overflow_hidden()
                                                        .line_clamp(2)
                                                        .child(title),
                                                )
                                                .on_click(cx.listener(move |_, _, _, cx| {
                                                    cx.emit(Open::Task(id))
                                                })),
                                        ),
                                    )
                                })
                                .collect::<Vec<_>>()
                        }),
                    )
                    .flex_1()
                    .min_h_0()
                    .w_full(),
                )
        });
    div()
        .id("kanban")
        .debug_selector(|| "kanban".into())
        .size_full()
        .flex()
        .p(px(12.))
        .gap(px(12.))
        .overflow_x_scroll()
        .children(lanes)
        .into_any_element()
}
