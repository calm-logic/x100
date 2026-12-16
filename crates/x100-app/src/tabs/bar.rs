use std::time::Duration;

use crate::zoom::px;
use gpui::{
    AnyElement, Bounds, ClickEvent, Context, MouseButton, MouseDownEvent, PathBuilder, Pixels,
    Point, Role, ScrollHandle, SharedString, Stateful, Window, canvas, div, point, prelude::*,
};

use super::strip::landing;
use super::{MainPanel, Open, Tab, TabId, Title};
use crate::chat::icons;
use crate::widgets::{self, HoverTip};
use crate::{notice, theme};

const LEAST: f32 = 76.;
const MOST: f32 = 180.;
const GAP: f32 = 2.;
const HEIGHT: f32 = 24.;
const CLOSED: f32 = 24.;
const ENDS: f32 = 2. * (END + GAP);
const END: f32 = 16.;
const SLACK: f32 = 4.;
const EDGE: f32 = 28.;
const NUDGE: f32 = 12.;

#[derive(Default)]
pub struct Bar {
    scroll: ScrollHandle,
    drag: Option<Drag>,
    width: Pixels,
    overflows: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    Back,
    On,
}

struct Drag {
    id: TabId,
    pressed: Pixels,
    at: Pixels,
    grabbed: Pixels,
    widths: Vec<(TabId, Pixels)>,
    moving: bool,
}

impl Drag {
    fn width(&self) -> Pixels {
        self.widths
            .iter()
            .find(|(id, _)| *id == self.id)
            .map_or(gpui::px(0.), |(_, w)| *w)
    }
}

impl Bar {
    pub fn reveal(&self, at: usize) {
        self.scroll.scroll_to_item(at);
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.as_ref().is_some_and(|d| d.moving)
    }

    fn overflows_now(&self) -> bool {
        let beyond = self.scroll.max_offset().x;
        let own = if self.overflows {
            px(ENDS)
        } else {
            gpui::px(0.)
        };
        beyond > own
    }

    fn has_more(&self, way: Way) -> bool {
        let (offset, most) = (self.scroll.offset().x, self.scroll.max_offset().x);
        match way {
            Way::Back => offset < gpui::px(-1.),
            Way::On => -offset < most - gpui::px(1.),
        }
    }

    fn turn(&self, way: Way) {
        let (room, offset) = (self.scroll.bounds(), self.scroll.offset());
        let slack = gpui::px(1.);
        let mut tabs = (0..self.scroll.children_count())
            .filter_map(|n| self.scroll.bounds_for_item(n))
            .map(|tab| (tab.left() + offset.x, tab.right() + offset.x));
        let by = match way {
            Way::Back => tabs
                .rfind(|(left, _)| *left < room.left() - slack)
                .map(|(left, right)| room.left() - left.min(right - room.size.width)),
            Way::On => tabs
                .find(|(left, right)| *right > room.right() + slack && *left > room.left() + slack)
                .map(|(left, _)| room.left() - left),
        };
        let Some(by) = by else { return };
        let x = (offset.x + by).clamp(-self.scroll.max_offset().x, gpui::px(0.));
        self.scroll.set_offset(point(x, offset.y));
    }

    fn order(&self, tabs: &[TabId]) -> Vec<TabId> {
        let Some(drag) = self.drag.as_ref().filter(|d| d.moving) else {
            return tabs.to_vec();
        };
        let mut others: Vec<TabId> = tabs.iter().copied().filter(|t| *t != drag.id).collect();
        let widths: Vec<f32> = others
            .iter()
            .filter_map(|id| drag.widths.iter().find(|(of, _)| of == id))
            .map(|(_, w)| f32::from(*w))
            .collect();
        let left = drag.at - drag.grabbed - self.scroll.bounds().left() - self.scroll.offset().x;
        let at = landing(&widths, f32::from(px(GAP)), f32::from(left));
        others.insert(at.min(others.len()), drag.id);
        others
    }

    fn nudge(&self, at: Pixels) -> bool {
        let (bounds, offset) = (self.scroll.bounds(), self.scroll.offset());
        let by = if at < bounds.left() + px(EDGE) {
            px(NUDGE)
        } else if at > bounds.right() - px(EDGE) {
            -px(NUDGE)
        } else {
            return false;
        };
        let x = (offset.x + by).clamp(-self.scroll.max_offset().x, gpui::px(0.));
        self.scroll.set_offset(point(x, offset.y));
        x != offset.x
    }
}

fn selector(id: TabId) -> String {
    match id {
        TabId::Core(tab) => format!("tab-{}", tab.name()),
        TabId::Item(n) => format!("tab-item-{n}"),
    }
}

impl MainPanel {
    fn press(&mut self, id: TabId, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let tabs = self.strip.tabs();
        let bounds: Vec<(TabId, Bounds<Pixels>)> = tabs
            .iter()
            .enumerate()
            .filter_map(|(i, id)| Some((*id, self.bar.scroll.bounds_for_item(i)?)))
            .collect();
        let Some((_, pressed)) = bounds.iter().find(|(of, _)| *of == id) else {
            return;
        };
        let at = event.position.x;
        self.bar.drag = Some(Drag {
            id,
            pressed: at,
            at,
            grabbed: at - pressed.left() - self.bar.scroll.offset().x,
            widths: bounds.iter().map(|(id, b)| (*id, b.size.width)).collect(),
            moving: false,
        });
        cx.notify();
    }

    fn dragged(&mut self, to: Point<Pixels>, _: Bounds<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = &mut self.bar.drag else {
            return;
        };
        drag.at = to.x;
        drag.moving |= (to.x - drag.pressed).abs() > px(SLACK);
        cx.notify();
    }

    pub(super) fn cancel_drag(&mut self, cx: &mut Context<Self>) {
        self.bar.drag = None;
        self.reveal_shown();
        cx.notify();
    }

    fn released(&mut self, cx: &mut Context<Self>) {
        let order = self.bar.order(&self.strip.tabs());
        let Some(drag) = self.bar.drag.take() else {
            return;
        };
        if !drag.moving {
            return;
        }
        let at = order.iter().position(|id| *id == drag.id);
        let before = at.and_then(|at| order.get(at + 1)).copied();
        self.strip.move_before(drag.id, before);
        self.reveal_shown();
        self.settle(cx);
    }

    fn title_of(&self, id: TabId) -> Title {
        match id {
            TabId::Core(tab) => Title::of(tab.name()),
            TabId::Item(_) => self
                .titles
                .get(&id)
                .cloned()
                .unwrap_or_else(|| Title::of("")),
        }
    }

    fn face(&self, id: TabId, shown: bool) -> gpui::Div {
        let title = self.title_of(id);
        div()
            .h(px(HEIGHT))
            .w_full()
            .flex()
            .items_center()
            .gap(px(5.))
            .pl(px(8.))
            .pr(px(19.))
            .rounded(px(6.))
            .text_size(px(theme::SMALL))
            .when(shown, |d| d.bg(theme::selected()))
            .children(title.dot.map(|colour| widgets::dot(6., colour)))
            .child(
                div()
                    .min_w_0()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(title.text),
            )
    }

    fn tab(&self, id: TabId, shown: bool, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        let name: SharedString = selector(id).into();
        let drawn = name.clone();
        let group: SharedString = format!("{name}-group").into();
        let unseen = matches!(id, TabId::Core(tab) if self.unseen.contains(&tab));
        let tip: SharedString = self.title_of(id).tip.into();
        widgets::reachable(widgets::clickable_active(name, shown))
            .debug_selector(move || drawn.to_string())
            .role(Role::Tab)
            .aria_label(tip.clone())
            .aria_selected(shown)
            .rounded(px(6.))
            .group(group.clone())
            .relative()
            .map(|d| match id {
                TabId::Core(_) => d.flex_none(),
                TabId::Item(_) => {
                    d.min_w(px(LEAST))
                        .max_w(px(MOST))
                        .when(!self.bar.is_dragging(), |d| {
                            d.tooltip_show_delay(Duration::from_millis(500))
                                .tooltip(move |_, cx| cx.new(|_| HoverTip(tip.clone())).into())
                        })
                }
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e, _, cx| this.press(id, e, cx)),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.show(id, cx)))
            .on_aux_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                if e.is_middle_click() {
                    this.close(id, cx);
                }
            }))
            .child(self.face(id, shown))
            .when(unseen, |d| d.child(changed_dot()))
            .child(self.close_button(id, shown, group, cx))
    }

    fn close_button(
        &self,
        id: TabId,
        shown: bool,
        group: SharedString,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let name: SharedString = format!("{}-close", selector(id)).into();
        let drawn = name.clone();
        let tip = format!("Close {}", self.title_of(id).text);
        widgets::reachable(widgets::icon_button(name, tip, false))
            .tab_stop(shown)
            .debug_selector(move || drawn.to_string())
            .absolute()
            .right(px(2.))
            .top(px((HEIGHT - 16.) / 2.))
            .size(px(16.))
            .rounded(px(5.))
            .opacity(if shown { 0.7 } else { 0. })
            .group_hover(group, |s| s.opacity(0.7))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.close(id, cx);
            }))
            .child(icons::drawn(CLOSE, 11.))
    }

    fn place(&self, width: Pixels) -> AnyElement {
        div()
            .debug_selector(|| "tab-place".into())
            .flex_none()
            .w(width)
            .h(px(HEIGHT))
            .rounded(px(6.))
            .border_1()
            .border_dashed()
            .border_color(theme::dim())
            .into_any_element()
    }

    fn floating(&self, drag: &Drag) -> impl IntoElement {
        let room = self.bar.scroll.bounds();
        let furthest = (room.size.width - drag.width()).max(gpui::px(0.));
        let left = (drag.at - drag.grabbed - room.left()).clamp(gpui::px(0.), furthest);
        div()
            .debug_selector(|| "tab-dragged".into())
            .absolute()
            .top_0()
            .left(left)
            .w(drag.width())
            .rounded(px(6.))
            .bg(theme::raised())
            .child(self.face(drag.id, true))
    }

    fn strip_of_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let room = self.bar.scroll.bounds().size.width;
        if room != self.bar.width {
            self.bar.width = room;
            self.reveal_shown();
        }
        let drag = self.bar.drag.as_ref().filter(|d| d.moving);
        if drag.is_some_and(|d| self.bar.nudge(d.at)) {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
        let shown = self.strip.shown();
        let tabs = self.bar.order(&self.strip.tabs()).into_iter().map(|id| {
            match drag.filter(|d| d.id == id) {
                Some(drag) => self.place(drag.width()),
                None => self.tab(id, shown == Some(id), cx).into_any_element(),
            }
        });
        let tabs: Vec<AnyElement> = tabs.collect();
        div()
            .key_context("TabStrip")
            .debug_selector(|| "tab-strip".into())
            .relative()
            .flex_1()
            .min_w(px(LEAST))
            .overflow_hidden()
            .child(
                div()
                    .id("tabs")
                    .role(Role::TabList)
                    .aria_label("Tabs")
                    .w_full()
                    .flex()
                    .gap(px(GAP))
                    .overflow_x_scroll()
                    .track_scroll(&self.bar.scroll)
                    .children(tabs),
            )
            .children(drag.map(|d| self.floating(d)))
            .child(widgets::while_dragging(
                &cx.entity(),
                |this| this.bar.drag.is_some(),
                Self::dragged,
                Self::released,
            ))
    }

    fn end(&self, way: Way, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.bar.overflows {
            return None;
        }
        let (id, tip, drawing) = match way {
            Way::Back => ("tabs-back", "Earlier tabs", BACK),
            Way::On => ("tabs-on", "Later tabs", ON),
        };
        let has_more = self.bar.has_more(way);
        let button = widgets::reachable(widgets::icon_button(id, tip, false))
            .debug_selector(move || id.into())
            .w(px(END))
            .h(px(HEIGHT))
            .when(!has_more, |b| b.opacity(0.3).cursor_default())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.bar.turn(way);
                cx.notify();
            }))
            .child(icons::drawn(drawing, 12.));
        Some(button.into_any_element())
    }

    fn measured(cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        canvas(
            move |_, _, cx| {
                let bar = &this.read(cx).bar;
                let now = bar.overflows_now();
                if now != bar.overflows {
                    cx.defer(move |cx| {
                        this.update(cx, |this, cx| {
                            this.bar.overflows = now;
                            cx.notify();
                        })
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_0()
    }

    fn icons(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let icon = |tab: Tab| {
            widgets::reachable(widgets::icon_button(
                ("tab-icon", tab as usize),
                tab.name(),
                false,
            ))
            .debug_selector(move || format!("tab-icon-{}", tab.name()))
            .relative()
            .on_click(cx.listener(move |this, _, _, cx| this.show(TabId::Core(tab), cx)))
            .child(icons::drawn(drawing(tab), 18.))
            .when(self.unseen.contains(&tab), |d| d.child(changed_dot()))
            .into_any_element()
        };
        let closed = self.strip.icons();
        let group = div().flex_initial().min_w(px(CLOSED)).flex().flex_wrap();
        (!closed.is_empty()).then(|| {
            (group.gap(px(GAP)).justify_end())
                .children(closed.into_iter().map(icon))
                .into_any_element()
        })
    }

    fn lead_run(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let lead = self.lead?;
        let button = widgets::reachable(widgets::icon_button(
            "lead-run",
            "Lead's run and raw terminal",
            false,
        ))
        .debug_selector(|| "lead-run".into())
        .on_click(cx.listener(move |this, _, _, cx| this.follow(Open::Agent(lead), cx)))
        .child(icons::drawn(icons::TERMINAL, 18.));
        Some(button.into_any_element())
    }

    pub(super) fn draw_bar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let paused = self.is_paused(cx);
        let tip = if paused {
            "Resume project"
        } else {
            "Pause project"
        };
        div()
            .flex_none()
            .flex()
            .gap(px(GAP))
            .px(px(8.))
            .py(px(4.))
            .items_center()
            .when(self.strip.shown().is_some(), |bar| {
                bar.children(self.end(Way::Back, cx))
                    .child(self.strip_of_tabs(window, cx))
                    .child(Self::measured(cx))
                    .children(self.end(Way::On, cx))
            })
            .when(self.strip.shown().is_none(), |bar| {
                bar.child(div().flex_1())
            })
            .children(self.icons(cx))
            .children(self.lead_run(cx))
            .children(
                (self.spec_notice.as_ref())
                    .map(|n| aside(notice::line(n)).debug_selector(|| "spec-notice".into())),
            )
            .children(self.pausing.as_ref().map(|n| aside(notice::line(n))))
            .when(paused, |d| {
                d.child(aside("Paused: no turn starts").debug_selector(|| "paused".into()))
            })
            .child(
                widgets::reachable(widgets::icon_button("pause", tip, paused))
                    .debug_selector(|| "pause".into())
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_pause(cx)))
                    .child(pause_icon(paused)),
            )
    }
}

fn aside(words: impl IntoElement) -> gpui::Div {
    div()
        .flex_shrink(1000.)
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(px(theme::SMALL))
        .text_color(theme::text())
        .child(words)
}

fn changed_dot() -> impl IntoElement {
    div()
        .debug_selector(|| "tab-changed".into())
        .absolute()
        .right(px(3.))
        .top(px(3.))
        .child(widgets::dot(5., theme::text()))
}

const BACK: &str = r#"<path d="M14.5 6l-6 6 6 6"/>"#;
const ON: &str = r#"<path d="M9.5 6l6 6-6 6"/>"#;
const CLOSE: &str = r#"<path d="M6 6l12 12M18 6L6 18"/>"#;

fn drawing(tab: Tab) -> &'static str {
    match tab {
        Tab::Specs => {
            r#"<path d="M6 3.5h8.5L19 8v12.5H6z"/><path d="M14 3.5V8.5h5M9 13h7M9 16.5h5"/>"#
        }
        Tab::Tasks => r#"<path d="M4 6.5l1.5 1.5L8.5 5M4 16.5l1.5 1.5 3-3M12 6.5h8M12 16.5h8"/>"#,
        Tab::Budget => r#"<path d="M4 20V10M10 20V4M16 20v-7M21 20H3"/>"#,
        Tab::Log => {
            r#"<path d="M9 6.5h11M9 12h11M9 17.5h11M4.5 6.5h.01M4.5 12h.01M4.5 17.5h.01"/>"#
        }
        Tab::Preview => {
            r#"<rect x="3" y="4.5" width="18" height="15" rx="2"/><path d="M3 9h18M6 6.8h.01"/>"#
        }
        Tab::Infra => {
            r#"<rect x="4" y="4" width="16" height="6.5" rx="1.5"/><rect x="4" y="13.5" width="16" height="6.5" rx="1.5"/><path d="M7.5 7.2h.01M7.5 16.8h.01"/>"#
        }
        Tab::Settings => {
            r#"<path d="M4 7h9M18 7h2M4 17h2M11 17h9"/><circle cx="15.5" cy="7" r="2.3"/><circle cx="8.5" cy="17" r="2.3"/>"#
        }
    }
}

fn pause_icon(paused: bool) -> impl IntoElement {
    let colour = theme::text();
    div().flex_none().size(px(16.)).child(
        canvas(
            |_, _, _| (),
            move |bounds: Bounds<Pixels>, (), window, _| {
                let s = f32::from(bounds.size.width.min(bounds.size.height));
                let o = bounds.origin;
                if paused {
                    let pts = [
                        point(o.x + gpui::px(s * 0.28), o.y + gpui::px(s * 0.16)),
                        point(o.x + gpui::px(s * 0.84), o.y + gpui::px(s * 0.50)),
                        point(o.x + gpui::px(s * 0.28), o.y + gpui::px(s * 0.84)),
                    ];
                    let mut tri = PathBuilder::fill();
                    tri.add_polygon(&pts, true);
                    if let Ok(path) = tri.build() {
                        window.paint_path(path, colour);
                    }
                } else {
                    let bw = gpui::px(s * 0.22);
                    let bh = gpui::px(s * 0.68);
                    let top = o.y + gpui::px(s * 0.16);
                    for left in [0.22, 0.56] {
                        let b =
                            Bounds::new(point(o.x + gpui::px(s * left), top), gpui::size(bw, bh));
                        window.paint_quad(gpui::fill(b, colour).corner_radii(px(1.5)));
                    }
                }
            },
        )
        .size_full(),
    )
}
