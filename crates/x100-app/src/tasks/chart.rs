//! The Tasks view in Chart form: how many tasks stood in each status over time, a stacked bar a
//! bucket, with the range to show and a legend that reads the latest bar. The series is the
//! daemon's `tasks.series`, under the view's own filter.

use std::time::Duration;

use gpui::{AnyElement, Context, SharedString, div, prelude::*, px, relative};
use x100_core::task_history::Range;
use x100_core::task_search::ALL;

use super::{TasksView, status_hue};
use crate::widgets::HoverTip;
use crate::{theme, widgets};

const PLOT_H: f32 = 220.;

pub(super) fn render(view: &mut TasksView, cx: &mut Context<TasksView>) -> AnyElement {
    let chosen = Range::EVERY.iter().position(|r| *r == view.range);
    let ranges = widgets::segments(
        "chart-ranges",
        chosen,
        Range::EVERY.map(|r| {
            let label = r.label();
            widgets::segment(("chart-range", r as usize), label, r == view.range)
                .debug_selector(move || format!("chart-range-{}", label.to_lowercase()))
                .on_click(cx.listener(move |this, _, _, cx| this.set_range(r, cx)))
                .into_any_element()
        }),
    );
    let body = match &view.series {
        None => message("Working out the tasks over time…"),
        Some(Err(e)) => message(e),
        Some(Ok(series)) if series.buckets.iter().all(|b| b.total() == 0) => {
            message("No tasks match the filter in this range.")
        }
        Some(Ok(series)) => {
            let top = series
                .buckets
                .iter()
                .map(|b| b.total())
                .max()
                .unwrap_or(1)
                .max(1);
            let latest = series.buckets.last().cloned();
            let bars = series.buckets.iter().enumerate().map(|(i, b)| {
                let words: SharedString = {
                    let counts: Vec<String> = b
                        .counts
                        .iter()
                        .map(|c| format!("{} {}", c.status.label(), c.tasks))
                        .collect();
                    format!(
                        "{}: {} tasks\n{}",
                        x100_client::words::moment(b.end),
                        b.total(),
                        counts.join(", ")
                    )
                    .into()
                };
                div()
                    .id(("chart-bar", i))
                    .debug_selector(move || format!("chart-bar-{i}"))
                    .flex_1()
                    .min_w(px(2.))
                    .h_full()
                    .flex()
                    .flex_col_reverse()
                    .tooltip_show_delay(Duration::from_millis(120))
                    .tooltip(move |_, cx| cx.new(|_| HoverTip(words.clone())).into())
                    .children(ALL.iter().filter_map(|s| {
                        let n = b.of(*s);
                        (n > 0).then(|| {
                            div()
                                .w_full()
                                .h(relative(n as f32 / top as f32))
                                .bg(status_hue(*s))
                        })
                    }))
            });
            let first = series.buckets.first().map(|b| b.start);
            let last = series.buckets.last().map(|b| b.end);
            let legend = ALL.iter().map(|s| {
                let n = latest.as_ref().map_or(0, |b| b.of(*s));
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .text_size(px(theme::TINY))
                    .text_color(if n > 0 { theme::body() } else { theme::dim() })
                    .child(widgets::dot(8., status_hue(*s)))
                    .child(format!("{} {n}", s.label()))
            });
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_none()
                                .h(px(PLOT_H))
                                .flex()
                                .flex_col()
                                .justify_between()
                                .text_size(px(theme::TINY))
                                .text_color(theme::dim())
                                .child(top.to_string())
                                .child("0"),
                        )
                        .child(
                            div()
                                .debug_selector(|| "chart-plot".into())
                                .flex_1()
                                .min_w_0()
                                .h(px(PLOT_H))
                                .flex()
                                .items_end()
                                .gap(px(2.))
                                .border_b_1()
                                .border_color(theme::line())
                                .children(bars),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .pl(px(20.))
                        .text_size(px(theme::TINY))
                        .text_color(theme::dim())
                        .child(first.map(x100_client::words::moment).unwrap_or_default())
                        .child(last.map(x100_client::words::moment).unwrap_or_default()),
                )
                .child(
                    div()
                        .debug_selector(|| "chart-legend".into())
                        .flex()
                        .flex_wrap()
                        .gap_x(px(14.))
                        .gap_y(px(6.))
                        .children(legend),
                )
                .into_any_element()
        }
    };
    div()
        .id("chart")
        .debug_selector(|| "chart".into())
        .size_full()
        .overflow_y_scroll()
        .p(px(16.))
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(theme::SMALL))
                        .text_color(theme::muted())
                        .child("Tasks by status over time"),
                )
                .child(ranges),
        )
        .child(body)
        .into_any_element()
}

fn message(words: &str) -> AnyElement {
    div()
        .py(px(24.))
        .text_size(px(theme::TEXT))
        .text_color(theme::dim())
        .child(words.to_owned())
        .into_any_element()
}
