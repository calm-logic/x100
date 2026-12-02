//! The Tasks view in Timeline form: a lane per worker that folds to its heading, each task a bar
//! on one time axis, planned work after the line that marks now. The whole of it scrolls
//! sideways when it is wider than the panel; the lines are laid out only while in view.

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px, uniform_list};
use x100_client::timeline::{Line, Timeline};
use x100_core::id::AgentId;

use super::{TasksView, status_hue};
use crate::{face, theme, widgets};

const LINE_H: f32 = 26.;
const LABEL_W: f32 = 260.;
/// The track is at least this wide, and wider by this much for every planned slot or hour shown,
/// so a long history or a long queue scrolls sideways rather than squeezing its bars.
const TRACK_MIN: f32 = 480.;
const PX_PER_BAR: f32 = 18.;

/// One row of the laid-out timeline: a lane's heading or one of its lines.
#[derive(Clone)]
enum Item {
    Lane {
        agent: Option<AgentId>,
        name: String,
        look: Option<x100_core::appearance::Appearance>,
        tasks: usize,
        collapsed: bool,
    },
    Line(Line),
}

fn items(tl: &Timeline) -> Vec<Item> {
    let mut out = Vec::new();
    for lane in &tl.lanes {
        out.push(Item::Lane {
            agent: lane.agent,
            name: lane.name.clone(),
            look: lane.appearance,
            tasks: lane.tasks,
            collapsed: lane.collapsed,
        });
        out.extend(lane.lines.iter().cloned().map(Item::Line));
    }
    out
}

pub(super) fn render(view: &mut TasksView, cx: &mut Context<TasksView>) -> AnyElement {
    let Some(tl) = view.timeline.clone() else {
        return div().into_any_element();
    };
    if tl.lanes.is_empty() {
        return div()
            .p(px(24.))
            .text_size(px(theme::TEXT))
            .text_color(theme::dim())
            .child("No tasks match the filter.")
            .into_any_element();
    }
    let all = items(&tl);
    let bars = all.iter().filter(|i| matches!(i, Item::Line(_))).count();
    let track = TRACK_MIN.max(bars as f32 * PX_PER_BAR);
    let width = LABEL_W + track + 24.;
    let now = tl.place(tl.now);
    let count = all.len();
    let list = uniform_list(
        "timeline",
        count,
        cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
            range
                .map(|i| item(i, &all[i], &tl, track, cx))
                .collect::<Vec<_>>()
        }),
    )
    .size_full();
    div()
        .id("timeline-scroll")
        .debug_selector(|| "timeline".into())
        .size_full()
        .overflow_x_scroll()
        .track_scroll(&view.timeline_scroll)
        .child(
            div()
                .w(px(width))
                .h_full()
                .flex()
                .flex_col()
                .child(axis(view, track))
                .child(
                    div().relative().flex_1().min_h_0().child(list).child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(px(LABEL_W + now * track))
                            .w(px(1.))
                            .bg(theme::ask())
                            .opacity(0.6),
                    ),
                ),
        )
        .into_any_element()
}

/// The time axis: the start, now, and the end, over the track.
fn axis(view: &TasksView, track: f32) -> impl IntoElement {
    let tl = view.timeline.as_ref().expect("laid out");
    let label = |at| x100_client::words::moment(at);
    let now = tl.place(tl.now);
    div()
        .flex_none()
        .h(px(26.))
        .flex()
        .items_center()
        .text_size(px(theme::TINY))
        .text_color(theme::dim())
        .child(div().w(px(LABEL_W)).pl(px(16.)).child("WORKER · TASK"))
        .child(
            div()
                .relative()
                .w(px(track))
                .h_full()
                // The start's time only where it leaves room for now's mark beside it.
                .when(now * track > 150., |d| {
                    d.child(div().absolute().left_0().top(px(6.)).child(label(tl.from)))
                })
                // Now's mark reads away from the nearer edge, so it stays inside the track.
                .child(
                    div()
                        .absolute()
                        .top(px(6.))
                        .when(now <= 0.5, |d| d.left(px(now * track + 4.)))
                        .when(now > 0.5, |d| d.right(px((1. - now) * track + 4.)))
                        .text_color(theme::ask())
                        .whitespace_nowrap()
                        .child(format!("now, {}", label(tl.now))),
                )
                .when(tl.until > tl.now && now <= 0.5, |d| {
                    d.child(
                        div()
                            .absolute()
                            .right_0()
                            .top(px(6.))
                            .child("planned \u{2192}"),
                    )
                }),
        )
}

fn item(
    at: usize,
    item: &Item,
    tl: &Timeline,
    track: f32,
    cx: &mut Context<TasksView>,
) -> AnyElement {
    match item {
        Item::Lane {
            agent,
            name,
            look,
            tasks,
            collapsed,
        } => {
            let agent = *agent;
            let key = name.to_lowercase().replace(' ', "-");
            widgets::clickable_active(("timeline-lane", at), true)
                .debug_selector(move || format!("timeline-lane-{key}"))
                .h(px(LINE_H))
                .w_full()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(12.))
                .bg(theme::raised())
                .on_click(cx.listener(move |this, _, _, cx| this.fold_lane(agent, cx)))
                .child(
                    div()
                        .w(px(10.))
                        .text_size(px(theme::TINY))
                        .child(if *collapsed { "\u{25b8}" } else { "\u{25be}" }),
                )
                .children(look.map(|l| face::face(16., l)))
                .child(
                    div()
                        .text_size(px(theme::SMALL))
                        .font_weight(FontWeight::MEDIUM)
                        .child(name.clone()),
                )
                .child(
                    div()
                        .text_size(px(theme::TINY))
                        .text_color(theme::dim())
                        .child(match tasks {
                            1 => "1 task".to_owned(),
                            n => format!("{n} tasks"),
                        }),
                )
                .into_any_element()
        }
        Item::Line(line) => {
            let colour = status_hue(line.status);
            let number = line.number;
            let title = div()
                .w(px(LABEL_W))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.))
                .pl(px(16. + 14. * line.depth as f32))
                .pr(px(8.))
                .text_size(px(theme::TINY))
                .text_color(if line.bar.is_some() {
                    theme::body()
                } else {
                    theme::dim()
                })
                .child(
                    div()
                        .flex_none()
                        .text_color(theme::dim())
                        .child(x100_core::task::task_code(number)),
                )
                .child(
                    div()
                        .min_w_0()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(line.title.clone()),
                );
            let bar = line.bar.map(|b| {
                let (from, to) = (tl.place(b.from), tl.place(b.to));
                let w = ((to - from) * track).max(4.);
                div()
                    .absolute()
                    .top(px(7.))
                    .left(px(from * track))
                    .w(px(w))
                    .h(px(LINE_H - 14.))
                    .rounded(px(4.))
                    .when(!b.planned, |d| d.bg(colour))
                    .when(b.planned, |d| {
                        d.border_1().border_color(colour).bg(theme::hover())
                    })
            });
            div()
                .id(("timeline-line", number))
                .debug_selector(move || format!("timeline-line-{number}"))
                .h(px(LINE_H))
                .w_full()
                .flex()
                .items_center()
                .hover(|s| s.bg(theme::hover()))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.open(line_id(this, number), cx)))
                .child(title)
                .child(div().relative().w(px(track)).h_full().children(bar))
                .into_any_element()
        }
    }
}

/// The task a line's number names, to open its thread.
fn line_id(view: &TasksView, number: usize) -> x100_core::id::TaskId {
    view.timeline
        .as_ref()
        .and_then(|tl| {
            tl.lanes
                .iter()
                .flat_map(|l| &l.lines)
                .find(|l| l.number == number)
                .map(|l| l.id)
        })
        .expect("a line on the timeline")
}
