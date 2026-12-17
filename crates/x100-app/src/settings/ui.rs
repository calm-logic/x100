use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use crate::zoom::px;
use gpui::{
    AnyElement, App, BoxShadow, ClickEvent, Context, Div, ElementId, Entity, FocusHandle,
    FontWeight, MouseButton, Rgba, Role, SharedString, Stateful, Window, div, point, prelude::*,
};

use crate::chat::icons;
use crate::input::TextInput;
use crate::{select, theme, widgets};

pub const AUTOSAVE_DEBOUNCE: Duration = Duration::from_millis(600);

struct HelpTooltip(SharedString);

impl Render for HelpTooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(320.))
            .px(px(10.))
            .py(px(7.))
            .rounded(px(8.))
            .bg(theme::raised())
            .shadow(vec![BoxShadow {
                color: gpui::hsla(0., 0., 0., 0.55),
                offset: point(px(0.), px(6.)),
                blur_radius: px(18.),
                spread_radius: px(0.),
                inset: false,
            }])
            .text_size(px(theme::TINY))
            .line_height(px(16.))
            .text_color(theme::body())
            .child(self.0.clone())
    }
}

pub fn help_icon(id: impl Into<ElementId>, tip: impl Into<SharedString>) -> Stateful<Div> {
    let tip: SharedString = tip.into();
    widgets::clickable(id)
        .flex_none()
        .size(px(15.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(10.))
        .line_height(px(10.))
        .tooltip_show_delay(Duration::from_millis(120))
        .tooltip(move |_, cx| cx.new(|_| HelpTooltip(tip.clone())).into())
        .child("?")
}

pub fn section_heading(
    id: &'static str,
    title: impl Into<SharedString>,
    help: Option<SharedString>,
    action: Option<AnyElement>,
) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .pt(px(14.))
        .pb(px(5.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(theme::SMALL))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::body())
                        .child(select::text(title.into())),
                )
                .children(help.map(|tip| {
                    help_icon(ElementId::Name(format!("section-help-{id}").into()), tip)
                })),
        )
        .children(action)
}

pub fn card(rows: Vec<AnyElement>) -> Div {
    div()
        .flex()
        .flex_col()
        .rounded(px(8.))
        .bg(theme::raised())
        .px(px(12.))
        .children(rows)
}

pub fn row(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    help: Option<SharedString>,
    control: impl IntoElement,
) -> Div {
    row_colored(id, label, theme::text(), help, control)
}

pub fn row_colored(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    color: Rgba,
    help: Option<SharedString>,
    control: impl IntoElement,
) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_x(px(12.))
        .gap_y(px(4.))
        .py(px(7.))
        .min_h(px(34.))
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(theme::TEXT))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(color)
                        .whitespace_nowrap()
                        .child(select::text(label.into())),
                )
                .children(help.map(|tip| help_icon(id, tip))),
        )
        .child(
            div()
                .flex_auto()
                .min_w_0()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(6.))
                .child(control),
        )
}

pub fn value_text(text: impl Into<SharedString>, color: Rgba) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .text_right()
        .text_size(px(theme::SMALL))
        .text_color(color)
        .child(select::text(text.into()))
}

pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    widgets::clickable(id)
        .flex_none()
        .px(px(8.))
        .py(px(3.))
        .rounded(px(6.))
        .text_size(px(theme::SMALL))
        .whitespace_nowrap()
        .child(label.into())
}

pub fn primary_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .px(px(10.))
        .py(px(3.))
        .rounded(px(6.))
        .bg(gpui::rgba(0xffffff18))
        .text_size(px(theme::SMALL))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::text())
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(|s| s.bg(gpui::rgba(0xffffff26)))
        .child(label.into())
}

pub fn danger_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    widgets::clickable(id)
        .flex_none()
        .px(px(8.))
        .py(px(3.))
        .rounded(px(6.))
        .text_size(px(theme::SMALL))
        .text_color(theme::error())
        .whitespace_nowrap()
        .child(label.into())
}

pub fn add_button(
    id: impl Into<ElementId>,
    selector: impl Into<SharedString>,
    tip: impl Into<SharedString>,
) -> Stateful<Div> {
    let selector = selector.into();
    widgets::icon_button(id, tip, false)
        .debug_selector(move || selector.to_string())
        .child(icons::plus(14.))
}

pub fn chip(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    widgets::clickable_active(id, on)
        .flex_none()
        .px(px(8.))
        .py(px(2.))
        .rounded(px(5.))
        .when(on, |d| d.bg(theme::selected()))
        .text_size(px(theme::TINY))
        .whitespace_nowrap()
        .child(label.into())
}

pub fn toggle(id: impl Into<ElementId>, on: bool, danger: bool) -> Stateful<Div> {
    let track = if on {
        if danger {
            theme::error()
        } else {
            theme::text()
        }
    } else {
        gpui::rgba(0xffffff24)
    };
    let knob = if on {
        if danger { theme::text() } else { theme::bg() }
    } else {
        theme::muted()
    };
    div()
        .id(id)
        .flex_none()
        .w(px(32.))
        .h(px(18.))
        .rounded_full()
        .p(px(2.))
        .bg(track)
        .flex()
        .items_center()
        .when(on, |d| d.justify_end())
        .when(!on, |d| d.justify_start())
        .cursor_pointer()
        .child(div().size(px(14.)).rounded_full().bg(knob))
}

pub fn checkbox(id: impl Into<ElementId>, checked: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .size(px(16.))
        .rounded(px(4.))
        .border_1()
        .border_color(if checked {
            theme::text()
        } else {
            gpui::rgba(0xffffff38)
        })
        .bg(if checked {
            theme::text()
        } else {
            gpui::rgba(0x00000000)
        })
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_size(px(11.))
        .font_weight(FontWeight::BOLD)
        .text_color(theme::bg())
        .when(checked, |d| d.child("\u{2713}"))
}

pub fn cog_icon(size: f32) -> impl IntoElement {
    div().flex_none().size(px(size)).child(
        gpui::canvas(
            |_, _, _| (),
            |bounds: gpui::Bounds<gpui::Pixels>, (), window, _| {
                let s = f32::from(bounds.size.width.min(bounds.size.height));
                let cx = f32::from(bounds.origin.x) + s * 0.5;
                let cy = f32::from(bounds.origin.y) + s * 0.5;
                let colour = theme::muted();
                let stroke = gpui::px((s * 0.095).clamp(1.1, 1.5));

                let r_inner = s * 0.15;
                let inner_pts: Vec<_> = (0..16)
                    .map(|i| {
                        let a = i as f32 * std::f32::consts::TAU / 16.;
                        point(
                            gpui::px(cx + r_inner * a.cos()),
                            gpui::px(cy + r_inner * a.sin()),
                        )
                    })
                    .collect();
                let mut inner = gpui::PathBuilder::stroke(stroke);
                inner.add_polygon(&inner_pts, true);
                if let Ok(path) = inner.build() {
                    window.paint_path(path, colour);
                }

                let r_body = s * 0.31;
                let body_pts: Vec<_> = (0..24)
                    .map(|i| {
                        let a = i as f32 * std::f32::consts::TAU / 24.;
                        point(
                            gpui::px(cx + r_body * a.cos()),
                            gpui::px(cy + r_body * a.sin()),
                        )
                    })
                    .collect();
                let mut body = gpui::PathBuilder::stroke(stroke);
                body.add_polygon(&body_pts, true);
                if let Ok(path) = body.build() {
                    window.paint_path(path, colour);
                }

                let r_tip = s * 0.44;
                for i in 0..8 {
                    let a = i as f32 * std::f32::consts::FRAC_PI_4;
                    let mut tooth = gpui::PathBuilder::stroke(gpui::px((s * 0.11).clamp(1.2, 1.7)));
                    tooth.move_to(point(
                        gpui::px(cx + r_body * a.cos()),
                        gpui::px(cy + r_body * a.sin()),
                    ));
                    tooth.line_to(point(
                        gpui::px(cx + r_tip * a.cos()),
                        gpui::px(cy + r_tip * a.sin()),
                    ));
                    if let Ok(path) = tooth.build() {
                        window.paint_path(path, colour);
                    }
                }
            },
        )
        .size_full(),
    )
}

pub fn input_box(selector: String, width: Option<f32>, input: Entity<TextInput>) -> Div {
    let base = div()
        .debug_selector(move || selector.clone())
        .px(px(8.))
        .py(px(3.))
        .rounded(px(6.))
        .bg(theme::bg())
        .child(input);
    match width {
        Some(w) => base.w(px(w)).flex_none(),
        None => base.flex_1().min_w_0(),
    }
}

pub type ClearAction = (
    String,
    Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>,
);

#[allow(clippy::too_many_arguments)]
pub fn folder_picker(
    id: impl Into<ElementId>,
    selector: String,
    value: Option<String>,
    placeholder: impl Into<SharedString>,
    min_width: f32,
    on_pick: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_clear: Option<ClearAction>,
) -> Div {
    let has_value = value.as_deref().is_some_and(|v| !v.is_empty());
    let shown: SharedString = match value.filter(|v| !v.is_empty()) {
        Some(v) => v.into(),
        None => placeholder.into(),
    };
    let picker_btn = widgets::clickable(id)
        .debug_selector(move || selector.clone())
        .flex_none()
        .min_w(px(min_width))
        .max_w(px(300.))
        .px(px(8.))
        .py(px(3.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .text_size(px(theme::SMALL))
        .on_click(on_pick)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .when(!has_value, |d| d.text_color(theme::body()))
                .child(shown),
        )
        .child(icons::drawn(icons::FOLDER, 14.));
    let picker_btn = widgets::tipped(picker_btn, "Choose a folder".into());
    div()
        .flex()
        .items_center()
        .justify_end()
        .gap(px(4.))
        .child(picker_btn)
        .when_some(on_clear.filter(|_| has_value), |d, (clear_sel, handler)| {
            d.child(
                widgets::icon_button(ElementId::Name(clear_sel.clone().into()), "Clear", false)
                    .debug_selector(move || clear_sel.clone())
                    .child(icons::drawn(icons::CLOSE, 13.))
                    .on_click(move |ev, window, cx| handler(ev, window, cx)),
            )
        })
}

#[allow(clippy::too_many_arguments)]
pub fn path_list_picker(
    prefix: &'static str,
    paths: &[PathBuf],
    on_add_folder: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_add_file: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_remove: impl Fn(usize, &ClickEvent, &mut Window, &mut App) + 'static + Clone,
) -> Div {
    let add_folder_sel = format!("{prefix}-add-folder");
    let add_file_sel = format!("{prefix}-add-file");
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(px(5.))
        .when(paths.is_empty(), |d| {
            d.child(
                div()
                    .text_size(px(theme::SMALL))
                    .text_color(theme::dim())
                    .child("None"),
            )
        })
        .children(paths.iter().enumerate().map(|(i, path)| {
            let label = path.display().to_string();
            let remove_sel = format!("{prefix}-remove-{i}");
            let on_remove = on_remove.clone();
            div()
                .flex_none()
                .max_w(px(260.))
                .pl(px(8.))
                .pr(px(4.))
                .py(px(2.))
                .rounded(px(5.))
                .bg(theme::bg())
                .flex()
                .items_center()
                .gap(px(5.))
                .text_size(px(theme::TINY))
                .text_color(theme::body())
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(select::text(label)),
                )
                .child(
                    widgets::icon_button(
                        ElementId::Name(remove_sel.clone().into()),
                        "Remove",
                        false,
                    )
                    .debug_selector(move || remove_sel.clone())
                    .size(px(18.))
                    .on_click(move |ev, window, cx| on_remove(i, ev, window, cx))
                    .child(icons::drawn(icons::CLOSE, 11.)),
                )
        }))
        .child(
            widgets::icon_button(
                ElementId::Name(add_folder_sel.clone().into()),
                "Add a folder",
                false,
            )
            .debug_selector(move || add_folder_sel.clone())
            .child(icons::drawn(icons::FOLDER_ADD, 15.))
            .on_click(on_add_folder),
        )
        .child(
            widgets::icon_button(
                ElementId::Name(add_file_sel.clone().into()),
                "Add a file",
                false,
            )
            .debug_selector(move || add_file_sel.clone())
            .child(icons::drawn(icons::FILE_ADD, 15.))
            .on_click(on_add_file),
        )
}

pub fn dropdown_option(
    id: impl Into<ElementId>,
    selector: String,
    label: impl Into<SharedString>,
    selected: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let label = label.into();
    widgets::reachable(widgets::clickable_active(id, selected))
        .role(Role::ListBoxOption)
        .aria_label(label.clone())
        .aria_selected(selected)
        .debug_selector(move || selector.clone())
        .flex()
        .items_center()
        .justify_between()
        .gap(px(10.))
        .px(px(8.))
        .py(px(5.))
        .rounded(px(5.))
        .text_size(px(theme::SMALL))
        .whitespace_nowrap()
        .when(selected, |d| d.bg(theme::selected()))
        .on_click(on_click)
        .child(label)
        .child(
            div()
                .w(px(12.))
                .text_size(px(theme::TINY))
                .child(if selected { "\u{2713}" } else { "" }),
        )
        .into_any_element()
}

#[derive(IntoElement)]
pub struct Dropdown {
    id: ElementId,
    selector: String,
    label: SharedString,
    min_width: f32,
    is_open: bool,
    on_toggle: Rc<Toggle>,
    items: Vec<AnyElement>,
}

type Toggle = dyn Fn(&bool, &mut Window, &mut App);

struct DropdownFocus {
    trigger: FocusHandle,
    menu: FocusHandle,
    enters: bool,
}

pub fn dropdown(
    id: impl Into<ElementId>,
    selector: String,
    label: impl Into<SharedString>,
    min_width: f32,
    is_open: bool,
    on_toggle: impl Fn(&bool, &mut Window, &mut App) + 'static,
    items: Vec<AnyElement>,
) -> Dropdown {
    Dropdown {
        id: id.into(),
        selector,
        label: label.into(),
        min_width,
        is_open,
        on_toggle: Rc::new(on_toggle),
        items,
    }
}

impl RenderOnce for Dropdown {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            selector,
            label,
            min_width,
            is_open,
            on_toggle,
            items,
        } = self;
        let state = window.use_keyed_state(id.clone(), cx, |_, cx| DropdownFocus {
            trigger: cx.focus_handle().tab_index(0).tab_stop(true),
            menu: cx.focus_handle(),
            enters: false,
        });
        let (trigger_focus, menu_focus) = {
            let s = state.read(cx);
            (s.trigger.clone(), s.menu.clone())
        };
        if !is_open && menu_focus.contains_focused(window, cx) {
            window.focus(&trigger_focus, cx);
        }
        if is_open && state.update(cx, |s, _| std::mem::take(&mut s.enters)) {
            let menu = menu_focus.clone();
            window.defer(cx, move |window, cx| {
                widgets::step_within(&menu, Window::focus_next, window, cx)
            });
        }
        let (pressed, keyed, escaped, left) = (
            on_toggle.clone(),
            on_toggle.clone(),
            on_toggle.clone(),
            on_toggle,
        );
        let clicked = state.clone();
        let trigger = widgets::reachable(widgets::clickable_active(id, is_open))
            .track_focus(&trigger_focus)
            .role(Role::Button)
            .aria_label(label.clone())
            .debug_selector(move || selector.clone())
            .flex_none()
            .min_w(px(min_width))
            .px(px(8.))
            .py(px(3.))
            .rounded(px(6.))
            .when(is_open, |d| d.bg(theme::selected()))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .text_size(px(theme::SMALL))
            .whitespace_nowrap()
            .when(!is_open, |d| {
                d.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    clicked.update(cx, |s, _| s.enters = true);
                    pressed(&true, window, cx)
                })
            })
            .on_click(move |event, window, cx| {
                if matches!(event, ClickEvent::Keyboard(_)) {
                    state.update(cx, |s, _| s.enters = !is_open);
                    keyed(&!is_open, window, cx);
                }
            })
            .child(label)
            .child(div().text_size(px(theme::TINY)).child("\u{25be}"));
        let menu = is_open.then(|| {
            widgets::confined(div(), &menu_focus)
                .occlude()
                .on_mouse_down_out(move |_, window, cx| left(&false, window, cx))
                .on_key_down(
                    move |event, window, cx| match event.keystroke.key.as_str() {
                        "down" => widgets::step_within(&menu_focus, Window::focus_next, window, cx),
                        "up" => widgets::step_within(&menu_focus, Window::focus_prev, window, cx),
                        _ => {}
                    },
                )
                .min_w(px(min_width.max(150.)))
                .p(px(4.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .rounded(px(8.))
                .bg(theme::raised())
                .shadow(vec![BoxShadow {
                    color: gpui::hsla(0., 0., 0., 0.6),
                    offset: point(px(0.), px(8.)),
                    blur_radius: px(24.),
                    spread_radius: px(0.),
                    inset: false,
                }])
                .children(items)
        });
        div()
            .relative()
            .flex_none()
            .on_key_down(move |event, window, cx| {
                if is_open && event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    escaped(&false, window, cx);
                }
            })
            .child(trigger)
            .children(menu.map(|menu| {
                div()
                    .absolute()
                    .top_full()
                    .right_0()
                    .pt(px(4.))
                    .child(gpui::deferred(
                        gpui::anchored()
                            .anchor(gpui::Anchor::TopRight)
                            .snap_to_window_with_margin(px(8.))
                            .child(menu),
                    ))
            }))
    }
}

#[cfg(test)]
mod tests;
