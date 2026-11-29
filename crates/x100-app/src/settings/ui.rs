//! Shared field components for both Project Settings and the System Settings modal:
//! compact single-line rows with `(?)` tooltip icons, right-floating values, plain flat buttons
//! (no glass style), sleek toggle switches, compact text inputs, and dropdown menus.

use std::path::PathBuf;
use std::time::Duration;

use gpui::{
    AnyElement, App, BoxShadow, ClickEvent, Context, Div, ElementId, Entity, FontWeight,
    MouseButton, MouseDownEvent, Rgba, SharedString, Stateful, Window, div, point, prelude::*,
};

use crate::input::TextInput;
use crate::{select, theme, widgets};

/// How long to wait after the last keystroke before auto-saving a text setting.
pub const AUTOSAVE_DEBOUNCE: Duration = Duration::from_millis(600);

/// Floating tooltip shown when hovering a setting's `(?)` icon.
struct HelpTooltip(SharedString);

impl Render for HelpTooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(crate::theme::px(320.))
            .px(crate::theme::px(10.))
            .py(crate::theme::px(7.))
            .rounded(crate::theme::px(8.))
            .bg(theme::raised())
            .shadow(vec![BoxShadow {
                color: gpui::hsla(0., 0., 0., 0.55),
                offset: point(crate::theme::px(0.), crate::theme::px(6.)),
                blur_radius: crate::theme::px(18.),
                spread_radius: crate::theme::px(0.),
                inset: false,
            }])
            .text_size(crate::theme::px(theme::TINY))
            .line_height(crate::theme::px(16.))
            .text_color(theme::body())
            .child(self.0.clone())
    }
}

/// A small borderless `?` icon that opens a tooltip with details about a setting or section.
pub fn help_icon(id: impl Into<ElementId>, tip: impl Into<SharedString>) -> Stateful<Div> {
    let tip: SharedString = tip.into();
    widgets::clickable(id)
        .flex_none()
        .size(crate::theme::px(15.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .text_size(crate::theme::px(10.))
        .line_height(crate::theme::px(10.))
        .tooltip_show_delay(Duration::from_millis(120))
        .tooltip(move |_, cx| cx.new(|_| HelpTooltip(tip.clone())).into())
        .child("?")
}

/// A compact section heading with an optional `(?)` tooltip and an optional right-side control
/// (such as `+` to connect a provider).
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
        .gap(crate::theme::px(8.))
        .pt(crate::theme::px(14.))
        .pb(crate::theme::px(5.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(crate::theme::px(6.))
                .child(
                    div()
                        .text_size(crate::theme::px(theme::SMALL))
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

/// A subtle borderless rounded card wrapping a group of setting rows.
pub fn card(rows: Vec<AnyElement>) -> Div {
    div()
        .flex()
        .flex_col()
        .rounded(crate::theme::px(8.))
        .bg(theme::raised())
        .px(crate::theme::px(12.))
        .children(rows)
}

/// A compact single-line setting row: label + optional `(?)` tooltip on the left, control/value
/// floating on the right. No subtext.
pub fn row(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    help: Option<SharedString>,
    control: impl IntoElement,
) -> Div {
    row_colored(id, label, theme::text(), help, control)
}

/// Like [`row`], with an explicit label colour (e.g. `theme::error()` for an unsafe setting).
pub fn row_colored(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    color: Rgba,
    help: Option<SharedString>,
    control: impl IntoElement,
) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(crate::theme::px(12.))
        .py(crate::theme::px(7.))
        .min_h(crate::theme::px(34.))
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(crate::theme::px(6.))
                .child(
                    div()
                        .text_size(crate::theme::px(theme::TEXT))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(color)
                        .whitespace_nowrap()
                        .child(select::text(label.into())),
                )
                .children(help.map(|tip| help_icon(id, tip))),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .justify_end()
                .gap(crate::theme::px(6.))
                .child(control),
        )
}

/// Right-aligned read-only value text for a setting row.
pub fn value_text(text: impl Into<SharedString>, color: Rgba) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .text_right()
        .text_size(crate::theme::px(theme::SMALL))
        .text_color(color)
        .child(select::text(text.into()))
}

/// A plain borderless compact secondary button (no glass style).
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    widgets::clickable(id)
        .flex_none()
        .px(crate::theme::px(8.))
        .py(crate::theme::px(3.))
        .rounded(crate::theme::px(6.))
        .text_size(crate::theme::px(theme::SMALL))
        .whitespace_nowrap()
        .child(label.into())
}

/// A plain compact primary button (no glass style).
pub fn primary_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .px(crate::theme::px(10.))
        .py(crate::theme::px(3.))
        .rounded(crate::theme::px(6.))
        .bg(gpui::rgba(0xffffff18))
        .text_size(crate::theme::px(theme::SMALL))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::text())
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(|s| s.bg(gpui::rgba(0xffffff26)))
        .child(label.into())
}

/// A plain borderless destructive/warning action (no glass style).
pub fn danger_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    widgets::clickable(id)
        .flex_none()
        .px(crate::theme::px(8.))
        .py(crate::theme::px(3.))
        .rounded(crate::theme::px(6.))
        .text_size(crate::theme::px(theme::SMALL))
        .text_color(theme::error())
        .whitespace_nowrap()
        .child(label.into())
}

/// A compact borderless square icon button (e.g. `+` or `×`).
pub fn icon_button(id: impl Into<ElementId>, glyph: &'static str) -> Stateful<Div> {
    widgets::clickable(id)
        .flex_none()
        .size(crate::theme::px(24.))
        .rounded(crate::theme::px(6.))
        .flex()
        .items_center()
        .justify_center()
        .text_size(crate::theme::px(theme::TEXT))
        .line_height(crate::theme::px(14.))
        .child(glyph)
}

/// A plain borderless toggle chip for multi-select lists (such as credential project scopes).
pub fn chip(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    widgets::clickable_active(id, on)
        .flex_none()
        .px(crate::theme::px(8.))
        .py(crate::theme::px(2.))
        .rounded(crate::theme::px(5.))
        .when(on, |d| d.bg(theme::selected()))
        .text_size(crate::theme::px(theme::TINY))
        .whitespace_nowrap()
        .child(label.into())
}

/// A sleek compact boolean toggle switch (monochrome white when active, red for danger).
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
        .w(crate::theme::px(32.))
        .h(crate::theme::px(18.))
        .rounded_full()
        .p(crate::theme::px(2.))
        .bg(track)
        .flex()
        .items_center()
        .when(on, |d| d.justify_end())
        .when(!on, |d| d.justify_start())
        .cursor_pointer()
        .child(div().size(crate::theme::px(14.)).rounded_full().bg(knob))
}

/// A compact monochrome checkbox for opt-in confirmation scopes.
pub fn checkbox(id: impl Into<ElementId>, checked: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .size(crate::theme::px(16.))
        .rounded(crate::theme::px(4.))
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
        .text_size(crate::theme::px(11.))
        .font_weight(FontWeight::BOLD)
        .text_color(theme::bg())
        .when(checked, |d| d.child("\u{2713}"))
}

/// A crisp vector settings cog icon (used beside row toggles on hover).
pub fn cog_icon(size: f32) -> impl IntoElement {
    div().flex_none().size(crate::theme::px(size)).child(
        gpui::canvas(
            |_, _, _| (),
            |bounds: gpui::Bounds<gpui::Pixels>, (), window, _| {
                let s = f32::from(bounds.size.width.min(bounds.size.height));
                let cx = f32::from(bounds.origin.x) + s * 0.5;
                let cy = f32::from(bounds.origin.y) + s * 0.5;
                let colour = theme::muted();
                let stroke = crate::theme::px((s * 0.095).clamp(1.1, 1.5));

                let r_inner = s * 0.15;
                let inner_pts: Vec<_> = (0..16)
                    .map(|i| {
                        let a = i as f32 * std::f32::consts::TAU / 16.;
                        point(
                            crate::theme::px(cx + r_inner * a.cos()),
                            crate::theme::px(cy + r_inner * a.sin()),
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
                            crate::theme::px(cx + r_body * a.cos()),
                            crate::theme::px(cy + r_body * a.sin()),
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
                    let mut tooth =
                        gpui::PathBuilder::stroke(crate::theme::px((s * 0.11).clamp(1.2, 1.7)));
                    tooth.move_to(point(
                        crate::theme::px(cx + r_body * a.cos()),
                        crate::theme::px(cy + r_body * a.sin()),
                    ));
                    tooth.line_to(point(
                        crate::theme::px(cx + r_tip * a.cos()),
                        crate::theme::px(cy + r_tip * a.sin()),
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

/// A compact borderless text field box.
pub fn input_box(selector: String, width: Option<f32>, input: Entity<TextInput>) -> Div {
    let base = div()
        .debug_selector(move || selector.clone())
        .px(crate::theme::px(8.))
        .py(crate::theme::px(3.))
        .rounded(crate::theme::px(6.))
        .bg(theme::bg())
        .child(input);
    match width {
        Some(w) => base.w(crate::theme::px(w)).flex_none(),
        None => base.flex_1().min_w_0(),
    }
}

/// Optional clear button for [`folder_picker`]: its debug selector and click handler.
pub type ClearAction = (
    String,
    Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>,
);

/// A compact folder picker field: clickable button showing the selected path (or placeholder)
/// instead of a naked text box, with an optional clear `×` button.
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
        .min_w(crate::theme::px(min_width))
        .max_w(crate::theme::px(300.))
        .px(crate::theme::px(8.))
        .py(crate::theme::px(3.))
        .rounded(crate::theme::px(6.))
        .flex()
        .items_center()
        .justify_between()
        .gap(crate::theme::px(8.))
        .text_size(crate::theme::px(theme::SMALL))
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
        .child(
            div()
                .flex_none()
                .text_size(crate::theme::px(theme::TINY))
                .text_color(theme::body())
                .child("Browse…"),
        );
    div()
        .flex()
        .items_center()
        .justify_end()
        .gap(crate::theme::px(4.))
        .child(picker_btn)
        .when_some(on_clear.filter(|_| has_value), |d, (clear_sel, handler)| {
            d.child(
                icon_button(ElementId::Name(clear_sel.clone().into()), "\u{00d7}")
                    .debug_selector(move || clear_sel.clone())
                    .on_click(move |ev, window, cx| handler(ev, window, cx)),
            )
        })
}

/// A multi-path picker: removable path chips plus `+ Folder` and `+ File` picker buttons.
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
        .gap(crate::theme::px(5.))
        .when(paths.is_empty(), |d| {
            d.child(
                div()
                    .text_size(crate::theme::px(theme::SMALL))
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
                .max_w(crate::theme::px(260.))
                .pl(crate::theme::px(8.))
                .pr(crate::theme::px(4.))
                .py(crate::theme::px(2.))
                .rounded(crate::theme::px(5.))
                .bg(theme::bg())
                .flex()
                .items_center()
                .gap(crate::theme::px(5.))
                .text_size(crate::theme::px(theme::TINY))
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
                    widgets::clickable(ElementId::Name(remove_sel.clone().into()))
                        .debug_selector(move || remove_sel.clone())
                        .flex_none()
                        .px(crate::theme::px(2.))
                        .on_click(move |ev, window, cx| on_remove(i, ev, window, cx))
                        .child("\u{00d7}"),
                )
        }))
        .child(
            button(ElementId::Name(add_folder_sel.clone().into()), "+ Folder")
                .debug_selector(move || add_folder_sel.clone())
                .on_click(on_add_folder),
        )
        .child(
            button(ElementId::Name(add_file_sel.clone().into()), "+ File")
                .debug_selector(move || add_file_sel.clone())
                .on_click(on_add_file),
        )
}

/// One option inside a [`dropdown`] menu.
pub fn dropdown_option(
    id: impl Into<ElementId>,
    selector: String,
    label: impl Into<SharedString>,
    selected: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    widgets::clickable_active(id, selected)
        .debug_selector(move || selector.clone())
        .flex()
        .items_center()
        .justify_between()
        .gap(crate::theme::px(10.))
        .px(crate::theme::px(8.))
        .py(crate::theme::px(5.))
        .rounded(crate::theme::px(5.))
        .text_size(crate::theme::px(theme::SMALL))
        .whitespace_nowrap()
        .when(selected, |d| d.bg(theme::selected()))
        .on_click(on_click)
        .child(label.into())
        .child(
            div()
                .w(crate::theme::px(12.))
                .text_size(crate::theme::px(theme::TINY))
                .child(if selected { "\u{2713}" } else { "" }),
        )
        .into_any_element()
}

/// A compact borderless dropdown select trigger and its deferred anchored popup menu.
///
/// Opens on mouse-down when closed; while open, clicking outside (including on the trigger itself)
/// triggers `on_close` cleanly without double-toggling.
#[allow(clippy::too_many_arguments)]
pub fn dropdown(
    id: impl Into<ElementId>,
    selector: String,
    label: impl Into<SharedString>,
    min_width: f32,
    open: bool,
    on_open: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    on_close: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    items: Vec<AnyElement>,
) -> Div {
    let menu_min_w = min_width.max(150.);
    let trigger = widgets::clickable_active(id, open)
        .debug_selector(move || selector.clone())
        .flex_none()
        .min_w(crate::theme::px(min_width))
        .px(crate::theme::px(8.))
        .py(crate::theme::px(3.))
        .rounded(crate::theme::px(6.))
        .when(open, |d| d.bg(theme::selected()))
        .flex()
        .items_center()
        .justify_between()
        .gap(crate::theme::px(8.))
        .text_size(crate::theme::px(theme::SMALL))
        .whitespace_nowrap()
        .when(!open, |d| d.on_mouse_down(MouseButton::Left, on_open))
        .child(label.into())
        .child(
            div()
                .text_size(crate::theme::px(theme::TINY))
                .child("\u{25be}"),
        );
    div().relative().flex_none().child(trigger).when(open, |d| {
        d.child(
            div()
                .absolute()
                .top_full()
                .right_0()
                .pt(crate::theme::px(4.))
                .child(gpui::deferred(
                    gpui::anchored()
                        .anchor(gpui::Anchor::TopRight)
                        .snap_to_window_with_margin(crate::theme::px(8.))
                        .child(
                            div()
                                .occlude()
                                .on_mouse_down_out(on_close)
                                .min_w(crate::theme::px(menu_min_w))
                                .p(crate::theme::px(4.))
                                .flex()
                                .flex_col()
                                .gap(crate::theme::px(2.))
                                .rounded(crate::theme::px(8.))
                                .bg(theme::raised())
                                .shadow(vec![BoxShadow {
                                    color: gpui::hsla(0., 0., 0., 0.6),
                                    offset: point(crate::theme::px(0.), crate::theme::px(8.)),
                                    blur_radius: crate::theme::px(24.),
                                    spread_radius: crate::theme::px(0.),
                                    inset: false,
                                }])
                                .children(items),
                        ),
                )),
        )
    })
}
