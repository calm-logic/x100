use std::ops::Range;

use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, uniform_list};

use crate::theme;
use crate::widgets::HoverTip;
use crate::zoom::px;

pub const ROW: f32 = 26.;
const CHAR: f32 = 7.4;
const MIN_WIDTH: f32 = 48.;
const MAX_WIDTH: f32 = 320.;
const SAMPLE: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub head: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

pub fn parse(data: &[u8], tab: bool, with_head: bool) -> Result<Table, String> {
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(if tab { b'\t' } else { b',' })
        .has_headers(false)
        .flexible(true)
        .from_reader(data);
    let mut records = reader.records();
    let first = if with_head { records.next() } else { None };
    let head = match first {
        Some(r) => r
            .map_err(|e| e.to_string())?
            .iter()
            .map(str::to_owned)
            .collect(),
        None => Vec::new(),
    };
    let rows = records
        .map(|r| {
            r.map(|r| r.iter().map(str::to_owned).collect())
                .map_err(|e| e.to_string())
        })
        .collect::<Result<_, _>>()?;
    Ok(Table { head, rows })
}

impl Table {
    pub fn columns(&self) -> usize {
        self.rows
            .iter()
            .map(Vec::len)
            .chain([self.head.len()])
            .max()
            .unwrap_or(0)
    }

    pub fn widths(&self) -> Vec<f32> {
        (0..self.columns())
            .map(|c| {
                let longest = std::iter::once(&self.head)
                    .chain(self.rows.iter().take(SAMPLE))
                    .filter_map(|r| r.get(c))
                    .map(|cell| first_line(cell).chars().count())
                    .max()
                    .unwrap_or(0);
                (longest as f32 * CHAR + 20.).clamp(MIN_WIDTH, MAX_WIDTH)
            })
            .collect()
    }

    pub fn extend(&mut self, more: Table) {
        self.rows.extend(more.rows);
    }
}

fn first_line(cell: &str) -> &str {
    cell.lines().next().unwrap_or("")
}

pub struct TableView {
    table: Table,
    widths: Vec<f32>,
    more: bool,
}

impl TableView {
    pub fn new(table: Table, more: bool) -> Self {
        let widths = table.widths();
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
    fn quoted_fields_with_commas_and_newlines_are_one_cell_each() {
        let data = b"name,note,count\n\"Ada, Countess\",\"first line\nsecond line\",3\nBob,\"said \"\"hi\"\"\",4\nshort\n";
        let t = parse(data, false, true).unwrap();
        assert_eq!(t.head, ["name", "note", "count"]);
        assert_eq!(t.rows.len(), 3);
        assert_eq!(t.rows[0], ["Ada, Countess", "first line\nsecond line", "3"]);
        assert_eq!(t.rows[1][1], "said \"hi\"");
        assert_eq!(t.rows[2], ["short"]);
        assert_eq!(t.columns(), 3);
        let widths = t.widths();
        assert!(widths.iter().all(|w| (MIN_WIDTH..=MAX_WIDTH).contains(w)));
        assert!(
            widths[0] > widths[2],
            "a column is as wide as what it holds"
        );
        let tsv = parse(b"a\tb\n1\t2\n", true, true).unwrap();
        assert_eq!(tsv.rows, [["1", "2"]]);
        let page = parse(b"5,6\n7,8\n", false, false).unwrap();
        assert_eq!(page.rows.len(), 2, "a later page has no header row");
    }
}
