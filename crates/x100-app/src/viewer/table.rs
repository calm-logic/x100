use std::ops::Range;

use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, uniform_list};

use crate::theme;
use crate::widgets::HoverTip;
use crate::zoom::px;

pub const ROW: f32 = 26.;
const CHAR: f32 = 7.4;
const MIN_WIDTH: f32 = 48.;
const MAX_WIDTH: f32 = 320.;
use x100_client::table::first_line;
pub use x100_client::table::{Table, parse};

pub fn widths(table: &Table) -> Vec<f32> {
    table
        .longest()
        .into_iter()
        .map(|chars| (chars as f32 * CHAR + 20.).clamp(MIN_WIDTH, MAX_WIDTH))
        .collect()
}

pub struct TableView {
    table: Table,
    widths: Vec<f32>,
    more: bool,
}

impl TableView {
    pub fn new(table: Table, more: bool) -> Self {
        let widths = widths(&table);
        Self {
            table,
            widths,
            more,
        }
    }

    pub fn table(&self) -> &Table {
        &self.table
    }

    pub fn add(&mut self, more: Table, still_more: bool, cx: &mut Context<Self>) {
        self.table.extend(more);
        self.more = still_more;
        cx.notify();
    }

    fn cells(&self, id: String, cells: &[String], header: bool) -> gpui::Div {
        let mut row = div()
            .flex()
            .h(px(ROW))
            .border_b_1()
            .border_color(theme::line())
            .when(header, |d| {
                d.bg(theme::raised()).font_weight(FontWeight::BOLD)
            });
        for (c, width) in self.widths.iter().enumerate() {
            let full = cells.get(c).cloned().unwrap_or_default();
            let shown = first_line(&full).to_owned();
            let tip: SharedString = full.clone().into();
            let cut = full.contains('\n') || shown.chars().count() as f32 * CHAR + 20. > *width;
            let cell = div()
                .id(SharedString::from(format!("{id}-{c}")))
                .debug_selector({
                    let id = id.clone();
                    move || format!("{id}-{c}")
                })
                .flex_none()
                .w(px(*width))
                .px(px(8.))
                .flex()
                .items_center()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .border_r_1()
                .border_color(theme::line())
                .child(shown)
                .when(cut, |d| {
                    d.tooltip(move |_, cx| cx.new(|_| HoverTip(tip.clone())).into())
                });
            row = row.child(cell);
        }
        row
    }
}

impl Render for TableView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let total: f32 = self.widths.iter().sum();
        let rows = self.table.rows.len();
        let count = format!(
            "{rows}{} rows · {} columns",
            if self.more { "+" } else { "" },
            self.table.columns()
        );
        div()
            .debug_selector(|| "table-view".into())
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(theme::SMALL))
            .text_color(theme::body())
            .child(
                div()
                    .debug_selector(|| "table-count".into())
                    .flex_none()
                    .px(px(12.))
                    .py(px(6.))
                    .text_color(theme::muted())
                    .child(count),
            )
            .child(
                div()
                    .id("table-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_x_scroll()
                    .child(
                        div()
                            .w(px(total))
                            .h_full()
                            .flex()
                            .flex_col()
                            .child(self.cells("table-head".into(), &self.table.head, true))
                            .child(
                                uniform_list(
                                    "table-rows",
                                    rows,
                                    cx.processor(move |this, range: Range<usize>, _, _| {
                                        range
                                            .map(|r| {
                                                this.cells(
                                                    format!("table-cell-{r}"),
                                                    &this.table.rows[r],
                                                    false,
                                                )
                                            })
                                            .collect::<Vec<_>>()
                                    }),
                                )
                                .flex_1()
                                .w(px(total)),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_column_is_as_wide_as_what_it_holds_within_limits() {
        let t = parse(
            b"name,count\nAda Lovelace of the long name that goes on and on and on,3\n",
            false,
            true,
        )
        .unwrap();
        let w = widths(&t);
        assert_eq!(w[0], MAX_WIDTH);
        assert_eq!(w[1], MIN_WIDTH);
    }
}
