use std::time::Duration;

use gpui::{
    AnyElement, BoxShadow, Context, Div, ElementId, FontWeight, KeyDownEvent, Stateful,
    StyleRefinement, div, point, prelude::*, uniform_list,
};
use x100_client::task_view::{Column, Field, Form, Value};
use x100_core::task_search::TaskFilter;

use super::{Menu, ROW_HEIGHT, TasksView, columns, filter_icon, status_hue};
use crate::chat::icons::drawn;
use crate::widgets::HoverTip;
use crate::zoom::px;
use crate::{theme, widgets};

fn icon_button(id: impl Into<ElementId>, selector: &'static str, on: bool) -> Stateful<Div> {
    widgets::clickable_active(id, on)
        .debug_selector(move || selector.into())
        .flex_none()
        .size(px(26.))
        .rounded(px(7.))
        .flex()
        .items_center()
        .justify_center()
        .when(on, |d| d.bg(theme::selected()))
}

const SEARCH: &str = r#"<circle cx="10.5" cy="10.5" r="6"/><path d="M15 15l5.5 5.5"/>"#;
const CLOSE: &str = r#"<path d="M6 6l12 12M18 6L6 18"/>"#;
const BACK: &str = r#"<path d="M14.5 6l-6 6 6 6"/>"#;
const TABLE: &str = r#"<rect x="3.5" y="4.5" width="17" height="15" rx="2"/><path d="M3.5 9.5h17M3.5 14.5h17M9 9.5v10"/>"#;
const LANES: &str = r#"<path d="M4 6h9M8 12h10M6 18h7"/>"#;
const BARS: &str = r#"<path d="M5 20V12M10 20V6M15 20v-9M20 20V9"/>"#;

fn form_icon(form: Form) -> &'static str {
    match form {
        Form::Table => TABLE,
        Form::Timeline => LANES,
        Form::Chart => BARS,
    }
}

fn popover(
    anchor: gpui::Anchor,
    width: f32,
    cx: &mut Context<TasksView>,
    body: impl IntoElement,
) -> impl IntoElement {
    gpui::deferred(
        gpui::anchored()
            .anchor(anchor)
            .snap_to_window_with_margin(px(8.))
            .child(
                div()
                    .id("tasks-popover")
                    .debug_selector(|| "tasks-popover".into())
                    .occlude()
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_menu(cx)))
                    .mt(px(4.))
                    .w(px(width))
                    .max_h(px(440.))
                    .overflow_y_scroll()
                    .p(px(6.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .rounded(px(10.))
                    .bg(theme::raised())
                    .shadow(vec![BoxShadow {
                        color: gpui::hsla(0., 0., 0., 0.6),
                        offset: point(px(0.), px(8.)),
                        blur_radius: px(24.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .child(body),
            ),
    )
    .with_priority(2)
}

fn pill(
    key: &'static str,
    words: Option<String>,
    cx: &mut Context<TasksView>,
    clear: impl Fn(&mut TasksView, &mut Context<TasksView>) + 'static,
) -> Div {
    div()
        .flex_none()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(4.))
        .pl(px(6.))
        .pr(px(2.))
        .h(px(20.))
        .rounded_full()
        .bg(theme::selected())
        .debug_selector(move || format!("tasks-pill-{key}"))
        .child(filter_icon(true))
        .children(words.map(|w| {
            div()
                .min_w_0()
                .max_w(px(180.))
                .text_size(px(theme::TINY))
                .text_color(theme::body())
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .child(w)
        }))
        .child(
            widgets::clickable(("tasks-pill-clear", key_id(key)))
                .debug_selector(move || format!("tasks-pill-clear-{key}"))
                .size(px(16.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    clear(this, cx);
                }))
                .child(drawn(CLOSE, 11.)),
        )
}

fn key_id(key: &str) -> usize {
    key.bytes()
        .fold(0usize, |h, b| h.wrapping_mul(31).wrapping_add(b as usize))
}

impl TasksView {
    pub(super) fn bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let now = self.now();
        let search = if self.searching {
            div()
                .flex_1()
                .min_w_0()
                .max_w(px(360.))
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(8.))
                .h(px(28.))
                .rounded(px(8.))
                .bg(theme::raised())
                .debug_selector(|| "tasks-search-field".into())
                .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                    if e.keystroke.key == "escape" {
                        cx.stop_propagation();
                        this.close_search(cx);
                    }
                }))
                .child(drawn(SEARCH, 14.))
                .child(div().flex_1().min_w_0().child(self.search.clone()))
                .child(
                    widgets::clickable("tasks-search-close")
                        .debug_selector(|| "tasks-search-close".into())
                        .flex_none()
                        .on_click(cx.listener(|this, _, _, cx| this.close_search(cx)))
                        .child(drawn(CLOSE, 12.)),
                )
                .into_any_element()
        } else {
            icon_button("tasks-search", "tasks-search", false)
                .tooltip_show_delay(Duration::from_millis(160))
                .tooltip(|_, cx| {
                    cx.new(|_| HoverTip("Search titles, descriptions and comments".into()))
                        .into()
                })
                .on_click(cx.listener(|this, _, window, cx| this.open_search(window, cx)))
                .child(drawn(SEARCH, 16.))
                .into_any_element()
        };
        let filters = (self.form != Form::Table).then(|| {
            let set: Vec<Field> = Field::EVERY
                .into_iter()
                .filter(|f| f.is_set(&self.folding.filter))
                .collect();
            let listing = matches!(self.menu, Some(Menu::Fields | Menu::Field(_)));
            let words: Vec<(Field, String)> = self.with_project(cx, |p| {
                set.iter()
                    .filter(|f| f.offered(p))
                    .map(|f| (*f, f.summary(p, &self.folding.filter, now)))
                    .collect()
            });
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(6.))
                .overflow_hidden()
                .child(
                    div()
                        .relative()
                        .flex_none()
                        .child(
                            icon_button("tasks-filter", "tasks-filter", listing)
                                .tooltip_show_delay(Duration::from_millis(160))
                                .tooltip(|_, cx| cx.new(|_| HoverTip("Filter".into())).into())
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.open_menu(Menu::Fields, cx)),
                                )
                                .child(filter_icon(listing)),
                        )
                        .when(listing, |d| {
                            let body = match self.menu {
                                Some(Menu::Field(f)) => {
                                    self.field_menu(f, true, cx).into_any_element()
                                }
                                _ => self.fields_menu(cx).into_any_element(),
                            };
                            d.child(div().absolute().top_full().left_0().child(popover(
                                gpui::Anchor::TopLeft,
                                280.,
                                cx,
                                body,
                            )))
                        }),
                )
                .children(words.into_iter().map(|(f, w)| {
                    let key = f.key();
                    div()
                        .id(("tasks-field-pill", key_id(key)))
                        .flex_none()
                        .min_w_0()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.menu = Some(Menu::Field(f));
                            cx.notify();
                        }))
                        .child(pill(key, Some(w), cx, move |this, cx| {
                            this.clear_field(f, cx)
                        }))
                }))
        });
        let form_open = self.menu == Some(Menu::Form);
        let form = div()
            .relative()
            .flex_none()
            .child(
                widgets::clickable_active("tasks-form", form_open)
                    .debug_selector(|| "tasks-form".into())
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(28.))
                    .px(px(9.))
                    .rounded(px(8.))
                    .when(form_open, |d| d.bg(theme::selected()))
                    .text_size(px(theme::SMALL))
                    .on_click(cx.listener(|this, _, _, cx| this.open_menu(Menu::Form, cx)))
                    .child(drawn(form_icon(self.form), 14.))
                    .child(self.form.label())
                    .child(div().text_size(px(theme::TINY)).child("\u{25be}")),
            )
            .when(form_open, |d| {
                let current = self.form;
                let body = div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .children(Form::EVERY.map(|f| {
                        let label = f.label();
                        widgets::clickable_active(("tasks-form-option", f as usize), f == current)
                            .debug_selector(move || format!("tasks-form-{}", label.to_lowercase()))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .px(px(8.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .text_size(px(theme::SMALL))
                            .when(f == current, |d| d.bg(theme::selected()))
                            .on_click(cx.listener(move |this, _, _, cx| this.set_form(f, cx)))
                            .child(drawn(form_icon(f), 14.))
                            .child(div().flex_1().child(label))
                            .child(
                                div()
                                    .w(px(12.))
                                    .text_size(px(theme::TINY))
                                    .child(if f == current { "\u{2713}" } else { "" }),
                            )
                    }));
                d.child(div().absolute().top_full().right_0().child(popover(
                    gpui::Anchor::TopRight,
                    170.,
                    cx,
                    body,
                )))
            });
        div()
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(8.))
            .border_b_1()
            .border_color(theme::line())
            .bg(theme::bg())
            .debug_selector(|| "tasks-bar".into())
            .child(search)
            .children(filters)
            .when(self.form == Form::Table || self.searching, |d| {
                d.child(div().flex_1().min_w_0())
            })
            .child(form)
    }

    fn fields_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let now = self.now();
        let summaries: Vec<(Field, Option<String>)> = self.with_project(cx, |p| {
            Field::EVERY
                .into_iter()
                .filter(|f| f.offered(p))
                .map(|f| {
                    let set = f.is_set(&self.folding.filter);
                    (f, set.then(|| f.summary(p, &self.folding.filter, now)))
                })
                .collect()
        });
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(heading("Filter by"))
            .children(summaries.into_iter().map(|(f, said)| {
                let key = f.key();
                widgets::clickable(("tasks-field", key_id(key)))
                    .debug_selector(move || format!("tasks-field-{key}"))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .text_size(px(theme::SMALL))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = Some(Menu::Field(f));
                        cx.notify();
                    }))
                    .child(div().flex_none().child(f.label()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(theme::TINY))
                            .text_color(theme::muted())
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(
                                said.and_then(|s| s.split_once(": ").map(|(_, v)| v.to_owned()))
                                    .unwrap_or_default(),
                            ),
                    )
                    .child(div().text_color(theme::dim()).child("\u{203a}"))
            }))
    }

    fn field_menu(&self, field: Field, back: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let now = self.now();
        let filter = &self.folding.filter;
        let choices = self.with_project(cx, |p| field.choices(p, filter, now));
        let set = field.is_set(filter);
        let key = field.key();
        let head = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .when(back, |d| {
                d.child(
                    icon_button("tasks-field-back", "tasks-field-back", false)
                        .size(px(20.))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.menu = Some(Menu::Fields);
                            cx.notify();
                        }))
                        .child(drawn(BACK, 12.)),
                )
            })
            .child(div().flex_1().child(heading(field.label())))
            .when(set, |d| {
                d.child(
                    widgets::clickable(("tasks-clear", key_id(key)))
                        .debug_selector(move || format!("tasks-clear-{key}"))
                        .px(px(6.))
                        .rounded(px(5.))
                        .text_size(px(theme::TINY))
                        .text_color(theme::muted())
                        .on_click(cx.listener(move |this, _, _, cx| this.clear_field(field, cx)))
                        .child("Clear"),
                )
            });
        let empty = choices.is_empty();
        let body = match field {
            Field::Level | Field::Priority | Field::Size => div()
                .flex()
                .flex_wrap()
                .gap(px(4.))
                .children(choices.into_iter().enumerate().map(|(i, c)| {
                    let value = c.value.clone();
                    widgets::clickable_active(("tasks-choice", key_id(key) * 64 + i), c.on)
                        .debug_selector(move || format!("tasks-choice-{key}-{i}"))
                        .px(px(9.))
                        .py(px(3.))
                        .rounded_full()
                        .text_size(px(theme::TINY))
                        .whitespace_nowrap()
                        .when(c.on, |d| d.bg(theme::selected()))
                        .when(!c.on, |d| d.border_1().border_color(theme::line()))
                        .on_click(cx.listener(move |this, _, _, cx| this.choose(&value, cx)))
                        .child(c.label)
                }))
                .into_any_element(),
            _ => div()
                .flex()
                .flex_col()
                .gap(px(1.))
                .children(choices.into_iter().enumerate().map(|(i, c)| {
                    let value = c.value.clone();
                    let mark: Option<AnyElement> = match &c.value {
                        Value::Status(s) => {
                            Some(widgets::dot(8., status_hue(*s)).into_any_element())
                        }
                        _ => None,
                    };
                    widgets::clickable_active(("tasks-choice", key_id(key) * 64 + i), c.on)
                        .debug_selector(move || format!("tasks-choice-{key}-{i}"))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(8.))
                        .py(px(5.))
                        .rounded(px(6.))
                        .text_size(px(theme::SMALL))
                        .on_click(cx.listener(move |this, _, _, cx| this.choose(&value, cx)))
                        .child(check(c.on, field.takes_many()))
                        .children(mark)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(c.label),
                        )
                }))
                .into_any_element(),
        };
        div()
            .debug_selector(move || format!("tasks-menu-{key}"))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(head)
            .child(body)
            .when(empty, |d| {
                d.child(
                    div()
                        .px(px(8.))
                        .text_size(px(theme::TINY))
                        .text_color(theme::dim())
                        .child("Nothing to choose from yet."),
                )
            })
    }

    fn header(&self, column: Column, cx: &mut Context<Self>) -> AnyElement {
        let open = self.menu == Some(Menu::Column(column));
        let set = column.is_set(&self.folding.filter);
        let name = column.label();
        let key: &'static str = match column {
            Column::Task => "task",
            Column::Agents => "agents",
            Column::Status => "status",
        };
        div()
            .relative()
            .flex()
            .items_center()
            .gap(px(6.))
            .min_w_0()
            .child(
                widgets::clickable_active(("tasks-head", column as usize), open || set)
                    .debug_selector(move || format!("tasks-head-{key}"))
                    .flex_none()
                    .px(px(4.))
                    .py(px(2.))
                    .rounded(px(5.))
                    .when(open, |d| d.bg(theme::selected()))
                    .text_size(px(theme::TINY))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::dim())
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.open_menu(Menu::Column(column), cx)),
                    )
                    .child(name.to_uppercase()),
            )
            .when(set, |d| {
                d.child(pill(key, None, cx, move |this, cx| {
                    this.clear_column(column, cx)
                }))
            })
            .when(open, |d| {
                let offered: Vec<Field> = self.with_project(cx, |p| {
                    column
                        .fields()
                        .iter()
                        .copied()
                        .filter(|f| f.offered(p))
                        .collect()
                });
                let body = div().flex().flex_col().gap(px(12.)).children(
                    offered
                        .into_iter()
                        .map(|f| self.field_menu(f, false, cx).into_any_element())
                        .collect::<Vec<_>>(),
                );
                let anchor = if column == Column::Task {
                    gpui::Anchor::TopLeft
                } else {
                    gpui::Anchor::TopRight
                };
                d.child(
                    div()
                        .absolute()
                        .top_full()
                        .when(column == Column::Task, |d| d.left_0())
                        .when(column != Column::Task, |d| d.right_0())
                        .child(popover(anchor, 280., cx, body)),
                )
            })
            .into_any_element()
    }

    pub(super) fn table(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let count = self.listed.len();
        let tree = if count == 0 {
            div()
                .p(px(24.))
                .text_size(px(theme::TEXT))
                .text_color(theme::dim())
                .child(if self.folding.filter.is_empty() {
                    "No tasks yet. The project lead plans them once it has a brief."
                } else if self.folding.filter == TaskFilter::open() {
                    "Nothing is in progress or planned."
                } else {
                    "No tasks match the filter."
                })
                .into_any_element()
        } else {
            uniform_list(
                "tasks",
                count,
                cx.processor(|this, range: std::ops::Range<usize>, _, _| {
                    this.laid = range.len();
                    range
                        .filter_map(|i| {
                            let id = this.listed.get(i)?;
                            Some(
                                this.rows[id]
                                    .0
                                    .clone()
                                    .cached(StyleRefinement::default().w_full().h(px(ROW_HEIGHT))),
                            )
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.scroll)
            .size_full()
            .into_any_element()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                columns(
                    self.header(Column::Task, cx),
                    self.header(Column::Agents, cx),
                    self.header(Column::Status, cx),
                )
                .debug_selector(|| "tasks-header".into())
                .flex_none()
                .py(px(8.)),
            )
            .child(div().flex_1().min_h_0().child(tree))
            .into_any_element()
    }
}

fn heading(text: &'static str) -> Div {
    div()
        .px(px(4.))
        .text_size(px(theme::TINY))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::dim())
        .child(text.to_uppercase())
}

fn check(on: bool, many: bool) -> Div {
    div()
        .flex_none()
        .size(px(14.))
        .when(many, |d| d.rounded(px(4.)))
        .when(!many, |d| d.rounded_full())
        .border_1()
        .border_color(if on { theme::text() } else { theme::line() })
        .when(on, |d| d.bg(theme::text()))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(10.))
        .text_color(theme::bg())
        .child(if on { "\u{2713}" } else { "" })
}
