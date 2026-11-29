//! Live chief activity feed for the chat window: folds the CEO's transcript into per-turn
//! thoughts and tool calls so the builder sees what the chief is doing in real time.
//!
//! Expanding a turn first shows a compact list of single horizontal lines (one per thought or
//! tool call). Clicking any individual line expands its full contents, formatted for humans:
//! shell commands show their description on the summary line and reveal the full command and
//! output on click; general tool inputs and JSON outputs are formatted as YAML instead of JSON.

use std::collections::BTreeSet;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::{
    AnimationExt, AnyElement, FontWeight, MouseButton, MouseDownEvent, ScrollHandle, SharedString,
    div, point, prelude::*,
};
use std::cell::Cell;
use std::rc::Rc;
use x100_core::time::Timestamp;
use x100_core::transcript::{Entry, Item};

use x100_core::fold::ProjectState;
use x100_core::id::AgentId;
use x100_core::party::Party;
use x100_core::task::TaskState;

use super::icons::{self, StepKind};
use crate::{select, theme, words};

/// Maximum bytes of input/output kept per tool call for expanded inspection.
const MAX_DETAIL_BYTES: usize = 6_000;
/// One-line summary width cap in characters.
const SUMMARY_CHARS: usize = 110;
/// How many single-line steps an expanded list shows before it scrolls inside itself, so a long
/// turn never pushes the composer down.
pub const VISIBLE_STEPS: usize = 25;
/// The height of one single-line step, and the gap between two.
const STEP_ROW: f32 = 20.;
const STEP_GAP: f32 = 4.;

/// One thought or tool call in a turn's activity stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActivityStep {
    Thought {
        /// When this thought first arrived in the transcript.
        at: Timestamp,
        text: String,
    },
    Tool {
        /// When the tool call arrived in the transcript.
        at: Timestamp,
        call: String,
        verb: String,
        target: String,
        /// Shell command text when the tool runs a command.
        command: Option<String>,
        /// Human description paired with the command or tool call, when provided.
        description: Option<String>,
        /// Formatted input details (YAML for general inputs, or extra YAML fields beside a
        /// shell command).
        input: String,
        /// Tool output, formatted as YAML when it is a JSON object or array, else plain text.
        output: String,
        done: bool,
        /// Why the step failed, when it did: the tool's error, or empty when it gave none.
        error: Option<String>,
    },
}

/// One turn of the chief's work, from `TurnStarted` to `TurnEnded`.
#[derive(Debug, Clone)]
pub struct TurnActivity {
    pub started_at: Timestamp,
    pub started_wall: Instant,
    pub ended_at: Option<Timestamp>,
    pub steps: Vec<ActivityStep>,
    /// Whether the turn's list of single-line steps is expanded.
    pub expanded: bool,
    /// Indices of individual steps whose full contents are expanded.
    pub expanded_steps: BTreeSet<usize>,
    /// Where the expanded list is scrolled to. It scrolls inside itself past
    /// [`VISIBLE_STEPS`] steps, and follows the newest step until the builder scrolls up.
    pub scroll: gpui::ScrollHandle,
    /// One render must not re-follow the foot while a non-final row is opening or closing.
    suppress_follow: Cell<bool>,
}

impl TurnActivity {
    fn new(started_at: Timestamp) -> Self {
        Self {
            started_at,
            started_wall: Instant::now(),
            ended_at: None,
            steps: Vec::new(),
            expanded: false,
            expanded_steps: BTreeSet::new(),
            scroll: gpui::ScrollHandle::new(),
            suppress_follow: Cell::new(false),
        }
    }

    /// Elapsed duration of this turn.
    pub fn elapsed(&self) -> Duration {
        if let Some(end) = self.ended_at {
            let ms = end.as_millis().saturating_sub(self.started_at.as_millis());
            return Duration::from_millis(ms);
        }
        // Prefer wall-clock elapsed since we saw the turn start; if reconnecting mid-turn on a
        // real clock, include time already elapsed before we attached.
        let wall = self.started_wall.elapsed();
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let since_start_ms = now_ms.saturating_sub(self.started_at.as_millis());
        // Only trust system clock delta when it looks like the same real-time clock (under 24h),
        // so fake-clock tests fall back cleanly to `started_wall.elapsed()`.
        if since_start_ms < 86_400_000 {
            Duration::from_millis(since_start_ms).max(wall)
        } else {
            wall
        }
    }

    pub fn is_live(&self) -> bool {
        self.ended_at.is_none()
    }
}

/// Accumulates the CEO's transcript entries into turns of thoughts and tool calls.
#[derive(Debug, Default)]
pub struct ActivityFeed {
    pub turns: Vec<TurnActivity>,
    /// Tracks when the CEO entered `AgentState::Working` even before `TurnStarted` arrives.
    pub working_since: Option<Instant>,
    pub live_expanded: bool,
}

impl ActivityFeed {
    pub fn set_working(&mut self, working: bool) {
        if working {
            if self.working_since.is_none() {
                self.working_since = Some(Instant::now());
            }
        } else {
            self.working_since = None;
        }
    }

    /// Folds one transcript entry into the feed. Returns true if the visible activity changed.
    pub fn push(&mut self, entry: &Entry) -> bool {
        match &entry.item {
            Item::StartPack { .. } | Item::Usage { .. } | Item::DriverChanged { .. } => false,
            Item::TurnStarted => {
                // Close any dangling previous turn before starting a fresh one.
                if let Some(last) = self.turns.last_mut()
                    && last.ended_at.is_none()
                {
                    last.ended_at = Some(entry.at);
                }
                let mut turn = TurnActivity::new(entry.at);
                turn.expanded = self.live_expanded;
                self.turns.push(turn);
                true
            }
            Item::Text { text } => {
                if text.trim().is_empty() {
                    return false;
                }
                let turn = self.active_turn(entry.at);
                if let Some(ActivityStep::Thought { text: prev, .. }) = turn.steps.last_mut() {
                    append_thought(prev, text);
                } else {
                    turn.steps.push(ActivityStep::Thought {
                        at: entry.at,
                        text: text.trim_start().to_owned(),
                    });
                }
                true
            }
            Item::ToolCall { call, name, input } => {
                let turn = self.active_turn(entry.at);
                let (verb, target, command, description, formatted) =
                    describe_tool_call(name, input);
                turn.steps.push(ActivityStep::Tool {
                    at: entry.at,
                    call: call.clone(),
                    verb,
                    target,
                    command,
                    description,
                    input: formatted,
                    output: String::new(),
                    done: false,
                    error: None,
                });
                true
            }
            Item::ToolOutput { call, chunk } => {
                let Some(turn) = self.turns.last_mut() else {
                    return false;
                };
                if let Some(ActivityStep::Tool { output, .. }) = turn
                    .steps
                    .iter_mut()
                    .rev()
                    .find(|s| matches!(s, ActivityStep::Tool { call: c, .. } if c == call))
                {
                    push_capped(output, chunk, MAX_DETAIL_BYTES);
                    return true;
                }
                false
            }
            Item::ToolResult {
                call,
                output,
                is_error,
            } => {
                let Some(turn) = self.turns.last_mut() else {
                    return false;
                };
                if let Some(ActivityStep::Tool {
                    output: buf,
                    done,
                    error,
                    ..
                }) = turn
                    .steps
                    .iter_mut()
                    .rev()
                    .find(|s| matches!(s, ActivityStep::Tool { call: c, .. } if c == call))
                {
                    *done = true;
                    let output = output.trim();
                    if *is_error {
                        // The result says why the step failed. A tool that streamed its output
                        // and ended with no result text has its reason in what it streamed.
                        let mut why = String::new();
                        push_capped(
                            &mut why,
                            if output.is_empty() {
                                buf.trim()
                            } else {
                                output
                            },
                            MAX_DETAIL_BYTES,
                        );
                        *error = Some(why);
                    } else if buf.is_empty() && !output.is_empty() {
                        push_capped(buf, output, MAX_DETAIL_BYTES);
                    }
                    return true;
                }
                false
            }
            Item::TurnEnded { .. } => {
                if let Some(last) = self.turns.last_mut()
                    && last.ended_at.is_none()
                {
                    last.ended_at = Some(entry.at);
                    return true;
                }
                false
            }
        }
    }

    /// Toggles whether turn `index` shows its list of single-line steps.
    pub fn toggle(&mut self, index: usize) {
        if let Some(turn) = self.turns.get_mut(index) {
            turn.expanded = !turn.expanded;
            if turn.is_live() {
                self.live_expanded = turn.expanded;
            }
        }
    }

    /// Toggles whether step `step_index` inside turn `turn_index` shows its full contents.
    pub fn toggle_step(&mut self, turn_index: usize, step_index: usize) {
        if let Some(turn) = self.turns.get_mut(turn_index)
            && step_index < turn.steps.len()
        {
            let was_at_foot = at_foot(&turn.scroll);
            let was_open = turn.expanded_steps.remove(&step_index);
            let final_step = step_index + 1 == turn.steps.len();
            if final_step {
                if was_open {
                    // The final row may have moved up to reveal its detail. On collapse, return
                    // to the foot so the row comes back to its original position.
                    turn.scroll.scroll_to_bottom();
                } else {
                    // GPUI applies this after the newly expanded child has been laid out, moving
                    // the final row up only as much as needed to reveal its detail.
                    turn.scroll.scroll_to_item(step_index);
                }
            } else {
                // Expanding a non-final row must not let the normal foot-follow shift its viewport
                // position. The list keeps its old offset while the detail grows below the row.
                turn.suppress_follow.set(was_at_foot);
            }
            if !was_open {
                turn.expanded_steps.insert(step_index);
            }
        }
    }

    /// Toggles the placeholder live block before any `TurnStarted` entry has arrived.
    pub fn toggle_live(&mut self) {
        self.live_expanded = !self.live_expanded;
        if let Some(last) = self.turns.last_mut()
            && last.is_live()
        {
            last.expanded = self.live_expanded;
        }
    }

    /// Index of the currently active (unended) turn, if any.
    pub fn live_index(&self) -> Option<usize> {
        self.turns.iter().rposition(|t| t.ended_at.is_none())
    }

    fn active_turn(&mut self, at: Timestamp) -> &mut TurnActivity {
        let needs_new = self.turns.last().is_none_or(|t| t.ended_at.is_some());
        if needs_new {
            let mut turn = TurnActivity::new(at);
            turn.expanded = self.live_expanded;
            self.turns.push(turn);
        }
        self.turns.last_mut().expect("turn exists")
    }
}

/// What the request being worked on has become: the tasks opened for it, how many are done, and
/// how many agents have worked on it, the chief included.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WorkSummary {
    pub done: usize,
    pub total: usize,
    pub agents: usize,
}

impl WorkSummary {
    /// The tasks opened since `since`, when the builder last wrote, and who took them.
    pub fn since(p: &ProjectState, since: Timestamp, ceo: Option<AgentId>) -> WorkSummary {
        let mut agents: BTreeSet<AgentId> = ceo.into_iter().collect();
        let (mut done, mut total) = (0, 0);
        for record in p.tasks().filter(|t| t.opened >= since) {
            total += 1;
            if matches!(record.state, TaskState::Done(..)) {
                done += 1;
            }
            if let Some(a) = record.state.assignment() {
                agents.insert(a.assignee);
                if let Party::Agent(delegator) = a.delegator {
                    agents.insert(delegator);
                }
            }
        }
        WorkSummary {
            done,
            total,
            agents: agents.len(),
        }
    }
}

/// What the chief is doing now, in a few words: the tool it is running, or thinking.
fn current_action(turn: &TurnActivity) -> (StepKind, String) {
    match turn.steps.last() {
        Some(ActivityStep::Tool {
            verb,
            target,
            done: false,
            ..
        }) => (
            StepKind::of_verb(verb),
            single_line(&words::step(verb, target), SUMMARY_CHARS),
        ),
        Some(_) => (StepKind::Think, "Thinking".to_owned()),
        None => (StepKind::Think, "Starting chief".to_owned()),
    }
}

/// The header of a live block: how long the chief has worked, and what the request has become.
fn working_header(elapsed: Duration, summary: WorkSummary) -> AnyElement {
    let elapsed = format_elapsed(elapsed);
    let words = if elapsed.is_empty() {
        "Working".to_owned()
    } else {
        format!("Working for {elapsed}")
    };
    div()
        .flex()
        .items_center()
        .gap(crate::theme::px(6.))
        .text_size(crate::theme::px(theme::SMALL))
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::text())
                .child(select::label(words)),
        )
        .when(summary.total > 0, |d| {
            d.child(
                div()
                    .debug_selector(|| "chat-activity-summary".into())
                    .flex()
                    .items_center()
                    .gap(crate::theme::px(4.))
                    .text_color(theme::muted())
                    .child(select::label(format!(
                        "· {} / {} {}, {}",
                        summary.done,
                        summary.total,
                        if summary.total == 1 { "task" } else { "tasks" },
                        summary.agents
                    )))
                    .child(icons::person(13.)),
            )
        })
        .into_any_element()
}

/// Text with a band of light running across it from left to right, over and over.
fn shining(id: impl Into<gpui::ElementId>, text: String) -> AnyElement {
    let chars: Vec<(usize, usize)> = text
        .char_indices()
        .map(|(i, c)| (i, i + c.len_utf8()))
        .collect();
    let base = gpui::Hsla::from(theme::muted());
    let lit = gpui::Hsla::from(theme::text());
    gpui::StyledText::new(text)
        .with_animation(
            id,
            gpui::Animation::new(Duration::from_millis(1800)).repeat(),
            move |styled, delta| {
                const BAND: f32 = 7.;
                let n = chars.len() as f32;
                let centre = -BAND + delta * (n + 2. * BAND);
                styled.with_highlights(chars.iter().enumerate().map(|(i, range)| {
                    let near = (1. - (i as f32 - centre).abs() / BAND).clamp(0f32, 1.);
                    let shine = near * near * (3. - 2. * near);
                    let color = gpui::Hsla {
                        l: base.l + (lit.l - base.l) * shine,
                        ..base
                    };
                    (
                        range.0..range.1,
                        gpui::HighlightStyle {
                            color: Some(color),
                            ..Default::default()
                        },
                    )
                }))
            },
        )
        .into_any_element()
}

/// The one line under a live block's header: what the chief is doing now, shining.
fn current_line(
    kind: StepKind,
    text: String,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    div()
        .id("chat-activity-current")
        .debug_selector(|| "chat-activity-current".into())
        .cursor_pointer()
        .flex()
        .items_center()
        .gap(crate::theme::px(8.))
        .py(crate::theme::px(1.))
        .text_size(crate::theme::px(theme::SMALL))
        .line_height(crate::theme::px(18.))
        .on_click(on_click)
        .child(icons::step(kind, 14.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(shining("chat-activity-shine", text)),
        )
        .into_any_element()
}

/// The height of `steps` single-line steps in an expanded list.
pub fn list_height(steps: usize) -> f32 {
    steps as f32 * STEP_ROW + steps.saturating_sub(1) as f32 * STEP_GAP
}

/// Formats a transcript timestamp in the builder's local clock, with no leading zero on the hour.
pub fn format_step_time(at: Timestamp) -> String {
    let Ok(at) =
        jiff::Timestamp::from_millisecond(i64::try_from(at.as_millis()).unwrap_or(i64::MAX))
    else {
        return "unknown time".to_owned();
    };
    at.to_zoned(jiff::tz::TimeZone::system())
        .strftime("%-I:%M %P")
        .to_string()
}

/// Whether a list is scrolled to its foot, as it was last laid out. One never laid out, or too
/// short to scroll, is.
fn at_foot(scroll: &gpui::ScrollHandle) -> bool {
    -scroll.offset().y >= scroll.max_offset().y - crate::theme::px(1.)
}

/// The icon-button under an expanded list that folds it, so a long list folds without scrolling
/// back up to its header.
fn fold_button(
    selector: String,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    crate::widgets::clickable(gpui::ElementId::Name(selector.clone().into()))
        .debug_selector(move || selector.clone())
        .flex_none()
        .self_start()
        .size(crate::theme::px(22.))
        .rounded(crate::theme::px(6.))
        .flex()
        .items_center()
        .justify_center()
        .tooltip(|_, cx| cx.new(|_| Tip("Fold the steps".into(), None)).into())
        .on_click(on_click)
        .child(icons::fold(14.))
        .into_any_element()
}

/// Moves a scroll handle to the point represented by a scrollbar track position.
fn scroll_to_track(scroll: &ScrollHandle, y: gpui::Pixels) {
    let bounds = scroll.bounds();
    let max = f32::from(scroll.max_offset().y);
    let height = f32::from(bounds.size.height);
    if max <= 0. || height <= 0. {
        return;
    }
    let content = height + max;
    let thumb = (height * height / content).clamp(24., height);
    let travel = (height - thumb).max(0.);
    let local = (f32::from(y - bounds.top()) - thumb / 2.).clamp(0., travel);
    let fraction = if travel == 0. { 0. } else { local / travel };
    scroll.set_offset(point(
        crate::theme::px(0.),
        crate::theme::px(-max * fraction),
    ));
}

/// A visible, draggable scrollbar for an expanded activity list. GPUI's scroll container handles
/// wheel input; this control makes the position discoverable and provides a precise drag target.
fn scrollbar(scroll: &ScrollHandle, selector: String) -> AnyElement {
    let bounds = scroll.bounds();
    let max = f32::from(scroll.max_offset().y);
    let height = f32::from(bounds.size.height);
    let content = height + max;
    let thumb_height = if max > 0. && height > 0. {
        (height * height / content).clamp(24., height)
    } else {
        height
    };
    let travel = (height - thumb_height).max(0.);
    let fraction = if max > 0. {
        (-f32::from(scroll.offset().y) / max).clamp(0., 1.)
    } else {
        0.
    };
    let thumb_top = travel * fraction;
    let active = Rc::new(Cell::new(false));
    let scroll_for_drag = scroll.clone();
    let active_for_drag = active.clone();
    let selector_for_drag = selector.clone();
    div()
        .id(gpui::ElementId::Name(selector.clone().into()))
        .debug_selector(move || selector.clone())
        .absolute()
        .top_0()
        .right_0()
        .h_full()
        .w(crate::theme::px(8.))
        .rounded(crate::theme::px(4.))
        .bg(theme::line())
        .child(
            div()
                .id(gpui::ElementId::Name(
                    format!("{selector_for_drag}-thumb").into(),
                ))
                .debug_selector(move || format!("{selector_for_drag}-thumb"))
                .absolute()
                .top(crate::theme::px(thumb_top))
                .right_0()
                .w(crate::theme::px(8.))
                .h(crate::theme::px(thumb_height))
                .rounded(crate::theme::px(4.))
                .bg(theme::muted()),
        )
        .on_mouse_down(MouseButton::Left, move |event: &MouseDownEvent, _, cx| {
            active_for_drag.set(true);
            scroll_to_track(&scroll_for_drag, event.position.y);
            cx.refresh_windows();
        })
        .on_mouse_move({
            let active = active.clone();
            let scroll = scroll.clone();
            move |event, _, cx| {
                if active.get() && event.pressed_button == Some(MouseButton::Left) {
                    scroll_to_track(&scroll, event.position.y);
                    cx.refresh_windows();
                }
            }
        })
        .on_mouse_up(MouseButton::Left, {
            let active = active.clone();
            move |_, _, _| active.set(false)
        })
        .into_any_element()
}

/// What hovering a control or a failed step shows.
struct Tip(SharedString, Option<&'static str>);

impl Render for Tip {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let selector = self.1;
        div()
            .when_some(selector, |d, s| d.debug_selector(move || s.into()))
            .max_w(crate::theme::px(520.))
            .px(crate::theme::px(9.))
            .py(crate::theme::px(5.))
            .rounded(crate::theme::px(7.))
            .bg(theme::raised())
            .border_1()
            .border_color(theme::line())
            .shadow(vec![gpui::BoxShadow {
                color: gpui::hsla(0., 0., 0., 0.55),
                offset: gpui::point(crate::theme::px(0.), crate::theme::px(4.)),
                blur_radius: crate::theme::px(14.),
                spread_radius: crate::theme::px(0.),
                inset: false,
            }])
            .text_size(crate::theme::px(theme::TINY))
            .line_height(crate::theme::px(15.))
            .text_color(theme::body())
            .child(self.0.clone())
    }
}

/// How a failed step says why: the tool's words, or that it gave none.
pub fn failure(error: &str) -> String {
    let error = error.trim();
    if error.is_empty() {
        "Failed, and the tool gave no reason.".to_owned()
    } else {
        format!("Failed: {error}")
    }
}

/// Renders one turn of the chief's work. A live turn shows how long it has run and what the
/// request has become, with the step it is on under it; clicking that step lists every step. A
/// finished turn is one line until clicked.
pub fn render_turn(
    index: usize,
    turn: &TurnActivity,
    live: Option<WorkSummary>,
    on_toggle_turn: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + Clone + 'static,
    on_toggle_step: impl Fn(usize, &gpui::ClickEvent, &mut gpui::Window, &mut gpui::App)
    + Clone
    + 'static,
) -> AnyElement {
    let (selector, header_selector) = if live.is_some() {
        (
            "chat-activity-live".to_owned(),
            "chat-activity-live-header".to_owned(),
        )
    } else {
        (
            format!("chat-activity-{index}"),
            format!("chat-activity-{index}-header"),
        )
    };
    let header = match live {
        Some(summary) => working_header(turn.elapsed(), summary),
        None => {
            let elapsed = format_elapsed(turn.elapsed());
            let steps = match turn.steps.len() {
                1 => "1 step".to_owned(),
                n => format!("{n} steps"),
            };
            let words = if elapsed.is_empty() {
                format!("Worked ({steps})")
            } else {
                format!("Worked for {elapsed} · {steps}")
            };
            div()
                .text_size(crate::theme::px(theme::SMALL))
                .child(select::label(words))
                .into_any_element()
        }
    };

    let body = if turn.expanded && !turn.steps.is_empty() {
        let last = turn.steps.len() - 1;
        // Follow the newest step while the list is at its foot; once the builder scrolls up it
        // stays where they put it, until they scroll back down.
        if !turn.suppress_follow.take() && at_foot(&turn.scroll) {
            turn.scroll.scroll_to_bottom();
        }
        let list_id = format!("{selector}-steps");
        let fold_selector = format!("{selector}-fold");
        let fold_toggle = on_toggle_turn.clone();
        Some(
            div()
                .flex()
                .flex_col()
                .gap(crate::theme::px(2.))
                .child(
                    div()
                        .id(gpui::ElementId::Name(list_id.into()))
                        .debug_selector(|| "chat-activity-details".into())
                        .mt(crate::theme::px(4.))
                        .max_h(crate::theme::px(list_height(VISIBLE_STEPS)))
                        .overflow_y_scroll()
                        .track_scroll(&turn.scroll)
                        .flex()
                        .flex_col()
                        .pr(crate::theme::px(10.))
                        .gap(crate::theme::px(STEP_GAP))
                        .children(turn.steps.iter().enumerate().map(|(i, step)| {
                            let step_open = turn.expanded_steps.contains(&i);
                            let toggle = on_toggle_step.clone();
                            let now = live.is_some() && i == last;
                            render_step_item(
                                index,
                                i,
                                step,
                                step_open,
                                now,
                                move |ev, window, cx| {
                                    cx.stop_propagation();
                                    toggle(i, ev, window, cx);
                                },
                            )
                        })),
                )
                .when(turn.steps.len() > VISIBLE_STEPS, |d| {
                    d.child(scrollbar(&turn.scroll, format!("{selector}-scrollbar")))
                })
                .child(fold_button(fold_selector, fold_toggle))
                .into_any_element(),
        )
    } else if live.is_some() {
        let (kind, text) = current_action(turn);
        Some(current_line(kind, text, on_toggle_turn.clone()))
    } else {
        None
    };

    div()
        .id(gpui::ElementId::Name(selector.clone().into()))
        .debug_selector(move || selector.clone())
        .w_full()
        .max_w(gpui::relative(0.96))
        .self_start()
        .py(crate::theme::px(4.))
        .flex()
        .flex_col()
        .gap(crate::theme::px(2.))
        .child(
            crate::widgets::clickable_active(
                gpui::ElementId::Name(header_selector.clone().into()),
                live.is_some(),
            )
            .debug_selector(move || header_selector.clone())
            .py(crate::theme::px(2.))
            .on_click(on_toggle_turn)
            .child(header),
        )
        .children(body)
        .into_any_element()
}

/// Renders the working state before the first `TurnStarted` transcript entry arrives.
pub fn render_starting(
    working_since: Instant,
    summary: WorkSummary,
    on_toggle: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + Clone + 'static,
) -> AnyElement {
    div()
        .id("chat-activity-live")
        .debug_selector(|| "chat-activity-live".into())
        .w_full()
        .max_w(gpui::relative(0.96))
        .self_start()
        .py(crate::theme::px(4.))
        .flex()
        .flex_col()
        .gap(crate::theme::px(2.))
        .child(
            crate::widgets::clickable_active("chat-activity-live-header", true)
                .debug_selector(|| "chat-activity-live-header".into())
                .py(crate::theme::px(2.))
                .on_click(on_toggle.clone())
                .child(working_header(working_since.elapsed(), summary)),
        )
        .child(current_line(
            StepKind::Think,
            "Starting chief".to_owned(),
            on_toggle,
        ))
        .into_any_element()
}

/// Whether a step has extra detail worth expanding beyond its single-line summary.
fn step_has_detail(step: &ActivityStep) -> bool {
    match step {
        ActivityStep::Thought { at: _, text } => {
            let trimmed = text.trim();
            trimmed.contains('\n') || trimmed.chars().count() > SUMMARY_CHARS
        }
        ActivityStep::Tool {
            command,
            input,
            output,
            error,
            ..
        } => {
            // A failed step always opens, to say why it failed.
            error.is_some()
                || command.as_deref().is_some_and(|c| !c.trim().is_empty())
                || !input.trim().is_empty()
                || !output.trim().is_empty()
        }
    }
}

/// Renders one step as a clickable single horizontal line, plus its full formatted contents when
/// `expanded` is true.
fn render_step_item(
    turn_idx: usize,
    step_idx: usize,
    step: &ActivityStep,
    expanded: bool,
    now: bool,
    on_toggle: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let sel = format!("chat-activity-step-{turn_idx}-{step_idx}");
    let detail_sel = format!("chat-activity-step-detail-{turn_idx}-{step_idx}");
    let expandable = step_has_detail(step);

    match step {
        ActivityStep::Thought { at, text } => {
            let time: SharedString = format_step_time(*at).into();
            let line = single_line(text, SUMMARY_CHARS);
            let row = if expandable {
                crate::widgets::clickable_active(
                    gpui::ElementId::Name(sel.clone().into()),
                    expanded,
                )
                .on_click(on_toggle)
            } else {
                div()
                    .id(gpui::ElementId::Name(sel.clone().into()))
                    .text_color(theme::body())
            }
            .debug_selector(move || sel.clone())
            .flex()
            .items_center()
            .gap(crate::theme::px(8.))
            .py(crate::theme::px(1.))
            .rounded(crate::theme::px(4.))
            .text_size(crate::theme::px(theme::SMALL))
            .line_height(crate::theme::px(18.))
            .child(icons::step(StepKind::Think, 14.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(if now {
                        shining(("chat-activity-shine", step_idx), line)
                    } else if expandable {
                        select::label(line).into_any_element()
                    } else {
                        select::text(line).into_any_element()
                    }),
            )
            .when(expandable, |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(crate::theme::px(theme::TINY))
                        .child(if expanded { "▾" } else { "▸" }),
                )
            });

            crate::widgets::clickable(format!("chat-activity-time-{turn_idx}-{step_idx}"))
                .tooltip(move |_, cx| {
                    cx.new(|_| Tip(time.clone(), Some("chat-activity-time-tip")))
                        .into()
                })
                .flex()
                .flex_col()
                .gap(crate::theme::px(4.))
                .child(row)
                .when(expanded && expandable, |d| {
                    d.child(
                        div()
                            .debug_selector(move || detail_sel.clone())
                            .ml(crate::theme::px(22.))
                            .px(crate::theme::px(8.))
                            .py(crate::theme::px(6.))
                            .rounded(crate::theme::px(6.))
                            .bg(theme::raised())
                            .text_size(crate::theme::px(theme::SMALL))
                            .line_height(crate::theme::px(18.))
                            .text_color(theme::body())
                            .child(select::text(SharedString::from(text.trim().to_owned()))),
                    )
                })
                .into_any_element()
        }
        ActivityStep::Tool {
            at,
            verb,
            target,
            command,
            input,
            output,
            done,
            error,
            ..
        } => {
            let time: SharedString = format_step_time(*at).into();
            let label = words::step(verb, target);
            let is_error = error.is_some();
            let error_text = error.as_deref().map(failure);
            // The failed-step tooltip owns the hover surface, so include the recorded time in
            // that tooltip too. Successful steps use the outer time tooltip below.
            let why = error_text
                .as_ref()
                .map(|text| format!("{text} · {}", format_step_time(*at)));
            let row = if expandable {
                crate::widgets::clickable_active(
                    gpui::ElementId::Name(sel.clone().into()),
                    expanded,
                )
                .on_click(on_toggle)
            } else {
                div()
                    .id(gpui::ElementId::Name(sel.clone().into()))
                    .text_color(theme::body())
            }
            .debug_selector(move || sel.clone())
            .flex()
            .items_center()
            .gap(crate::theme::px(8.))
            .py(crate::theme::px(1.))
            .rounded(crate::theme::px(4.))
            .text_size(crate::theme::px(theme::SMALL))
            .line_height(crate::theme::px(18.))
            .when_some(why.clone(), |d, why| {
                let tip: SharedString = why.into();
                d.tooltip(move |_, cx| {
                    cx.new(|_| Tip(tip.clone(), Some("chat-activity-error-tip")))
                        .into()
                })
            })
            .child(icons::step(StepKind::of_verb(verb), 14.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .font_weight(if expanded {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .when(is_error, |d| d.text_color(theme::error()))
                    .child(if now && !done {
                        shining(
                            ("chat-activity-shine", step_idx),
                            single_line(&label, SUMMARY_CHARS),
                        )
                    } else if expandable {
                        select::label(single_line(&label, SUMMARY_CHARS)).into_any_element()
                    } else {
                        select::text(single_line(&label, SUMMARY_CHARS)).into_any_element()
                    }),
            )
            .when(expandable, |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(crate::theme::px(theme::TINY))
                        .child(if expanded { "▾" } else { "▸" }),
                )
            });

            let cmd_text = command
                .as_deref()
                .map(str::trim)
                .filter(|c| !c.is_empty())
                .map(|c| format!("$ {c}"));
            let input_text = input.trim().to_owned();
            let output_text = format_output(output);
            // The reason is said first; output that only repeats it is not said again.
            let output_text = if error.as_deref().is_some_and(|e| e.trim() == output_text) {
                String::new()
            } else {
                output_text
            };
            let error_sel = format!("chat-activity-step-error-{turn_idx}-{step_idx}");

            crate::widgets::clickable(format!("chat-activity-time-{turn_idx}-{step_idx}"))
                .tooltip(move |_, cx| {
                    cx.new(|_| Tip(time.clone(), Some("chat-activity-time-tip")))
                        .into()
                })
                .flex()
                .flex_col()
                .gap(crate::theme::px(4.))
                .child(row)
                .when(expanded && expandable, |d| {
                    d.child(
                        div()
                            .debug_selector(move || detail_sel.clone())
                            .ml(crate::theme::px(22.))
                            .px(crate::theme::px(8.))
                            .py(crate::theme::px(6.))
                            .rounded(crate::theme::px(6.))
                            .bg(theme::raised())
                            .flex()
                            .flex_col()
                            .gap(crate::theme::px(6.))
                            .when_some(error_text, |box_div, why| {
                                box_div.child(
                                    div()
                                        .debug_selector(move || error_sel.clone())
                                        .text_size(crate::theme::px(theme::SMALL))
                                        .line_height(crate::theme::px(18.))
                                        .text_color(theme::error())
                                        .child(select::text(why)),
                                )
                            })
                            .when_some(cmd_text, |box_div, cmd| {
                                box_div.child(
                                    div()
                                        .font_family(theme::MONO)
                                        .text_size(crate::theme::px(theme::TINY))
                                        .line_height(crate::theme::px(16.))
                                        .text_color(theme::text())
                                        .child(select::text(cmd)),
                                )
                            })
                            .when(!input_text.is_empty(), |box_div| {
                                box_div.child(
                                    div()
                                        .font_family(theme::MONO)
                                        .text_size(crate::theme::px(theme::TINY))
                                        .line_height(crate::theme::px(15.))
                                        .text_color(theme::muted())
                                        .child(select::text(input_text)),
                                )
                            })
                            .when(!output_text.is_empty(), |box_div| {
                                box_div.child(
                                    div()
                                        .font_family(theme::MONO)
                                        .text_size(crate::theme::px(theme::TINY))
                                        .line_height(crate::theme::px(15.))
                                        .text_color(if is_error {
                                            theme::error()
                                        } else {
                                            theme::body()
                                        })
                                        .child(select::text(output_text)),
                                )
                            }),
                    )
                })
                .into_any_element()
        }
    }
}

/// An elapsed time as every client writes one, `14s`, `1m 24s` or `1h 2m`, and nothing under a
/// second, when a turn has only begun.
pub fn format_elapsed(d: Duration) -> String {
    if d.as_secs() == 0 {
        String::new()
    } else {
        x100_client::words::duration(d)
    }
}

fn append_thought(prev: &mut String, next: &str) {
    if prev.len() >= MAX_DETAIL_BYTES {
        return;
    }
    let needs_break = prev
        .chars()
        .last()
        .is_some_and(|c| matches!(c, '.' | '!' | '?' | ':'))
        && next
            .chars()
            .next()
            .is_some_and(|c| !c.is_whitespace() && c.is_uppercase());
    if needs_break {
        prev.push('\n');
    }
    push_capped(prev, next, MAX_DETAIL_BYTES);
}

fn push_capped(buf: &mut String, extra: &str, limit: usize) {
    if buf.len() >= limit {
        return;
    }
    let left = limit - buf.len();
    if extra.len() <= left {
        buf.push_str(extra);
    } else {
        let mut cut = left;
        while cut > 0 && !extra.is_char_boundary(cut) {
            cut -= 1;
        }
        buf.push_str(&extra[..cut]);
        buf.push('…');
    }
}

fn single_line(text: &str, max_chars: usize) -> String {
    // Use the first non-empty line so multi-line thoughts show their opening sentence.
    let first = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    if first.chars().count() > max_chars {
        let clipped: String = first.chars().take(max_chars).collect();
        format!("{clipped}…")
    } else {
        first.to_owned()
    }
}

/// Extracts a human verb, single-line summary target, optional command/description pair, and
/// YAML-formatted input details from a tool call.
fn describe_tool_call(
    name: &str,
    input: &serde_json::Value,
) -> (String, String, Option<String>, Option<String>, String) {
    let raw = name.rsplit("__").next().unwrap_or(name);
    let verb = match raw.to_ascii_lowercase().as_str() {
        "read" | "read_file" => "Read".to_owned(),
        "write" | "write_file" => "Write".to_owned(),
        "edit" | "edit_file" | "replace" => "Edit".to_owned(),
        "bash" | "shell" | "run_command" | "command" | "commandexecution" => "Run".to_owned(),
        "grep" | "glob" | "search" | "find" | "find_by_name" | "grep_search" => "Search".to_owned(),
        "message" | "send_message" => "Message".to_owned(),
        "set_up" => "Set up project".to_owned(),
        "delegate" | "open_task" => "Delegate".to_owned(),
        "hire" | "add_lead" | "add_worker" => "Hire".to_owned(),
        "report" => "Report".to_owned(),
        other => {
            let spaced = other.replace(['_', '-'], " ");
            let mut chars = spaced.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => "Tool".to_owned(),
            }
        }
    };

    let (command, description, rest_yaml) = match input {
        serde_json::Value::Object(map) => {
            let cmd_key = ["command", "CommandLine"].into_iter().find(|k| {
                map.get(*k)
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| !s.trim().is_empty())
            });
            let cmd = cmd_key.and_then(|k| map.get(k)?.as_str().map(|s| s.trim().to_owned()));
            let desc = map
                .get("description")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            if cmd.is_some() {
                // Keep only extra fields outside command/description so expanded view does not
                // repeat what is already shown cleanly.
                let mut rest = serde_json::Map::new();
                for (k, v) in map {
                    if Some(k.as_str()) == cmd_key || k == "description" {
                        continue;
                    }
                    rest.insert(k.clone(), v.clone());
                }
                let yaml = if rest.is_empty() {
                    String::new()
                } else {
                    format_yaml(&serde_json::Value::Object(rest))
                };
                (cmd, desc, yaml)
            } else {
                (None, desc, format_yaml(input))
            }
        }
        _ => (None, None, format_yaml(input)),
    };

    // When a command has a description, show the description on the summary line so the builder
    // reads the intent first and clicks to inspect the full command.
    let target = if command.is_some() {
        description
            .as_deref()
            .or(command.as_deref())
            .unwrap_or_default()
            .to_owned()
    } else {
        description
            .clone()
            .or_else(|| telling_arg(input))
            .unwrap_or_default()
    };

    (
        verb,
        single_line(&target, SUMMARY_CHARS),
        command,
        description,
        rest_yaml,
    )
}

const TELLING_KEYS: [&str; 14] = [
    "description",
    "file_path",
    "path",
    "Path",
    "task",
    "command",
    "CommandLine",
    "pattern",
    "query",
    "title",
    "summary",
    "name",
    "note",
    "body",
];

fn telling_arg(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        serde_json::Value::Object(map) => TELLING_KEYS
            .iter()
            .find_map(|k| {
                map.get(*k)
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
            })
            .map(|s| s.trim().to_owned())
            .or_else(|| {
                if map.len() == 1 {
                    map.values()
                        .next()
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .map(|s| s.trim().to_owned())
                } else {
                    map.values().find_map(telling_arg)
                }
            }),
        _ => None,
    }
}

/// Formats tool output: JSON objects and arrays become clean YAML; plain text stays readable.
pub fn format_output(output: &str) -> String {
    let trimmed = output.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let looks_json = (trimmed.starts_with('{') && trimmed.ends_with('}'))
        || (trimmed.starts_with('[') && trimmed.ends_with(']'));
    if looks_json
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed)
        && matches!(
            val,
            serde_json::Value::Object(_) | serde_json::Value::Array(_)
        )
    {
        return format_yaml(&val);
    }
    trimmed.to_owned()
}

/// Formats a JSON value as human-readable YAML with block scalars for multiline strings.
pub fn format_yaml(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => String::new(),
        serde_json::Value::Object(map) if map.is_empty() => String::new(),
        serde_json::Value::String(s) => s.clone(),
        other => {
            let mut out = String::new();
            write_yaml(other, 0, &mut out);
            let mut s = out.trim_end().to_owned();
            if s.len() > MAX_DETAIL_BYTES {
                let mut cut = MAX_DETAIL_BYTES;
                while cut > 0 && !s.is_char_boundary(cut) {
                    cut -= 1;
                }
                s.truncate(cut);
                s.push('…');
            }
            s
        }
    }
}

fn write_yaml(value: &serde_json::Value, indent: usize, out: &mut String) {
    let pad = " ".repeat(indent);
    match value {
        serde_json::Value::Null => out.push_str("null"),
        serde_json::Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        serde_json::Value::Number(n) => out.push_str(&n.to_string()),
        serde_json::Value::String(s) => write_yaml_string(s, indent, out),
        serde_json::Value::Array(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push('\n');
                    out.push_str(&pad);
                }
                match item {
                    serde_json::Value::Object(map) if !map.is_empty() => {
                        out.push_str("- ");
                        for (j, (k, v)) in map.iter().enumerate() {
                            if j > 0 {
                                out.push('\n');
                                out.push_str(&pad);
                                out.push_str("  ");
                            }
                            write_yaml_kv(k, v, indent + 2, out);
                        }
                    }
                    serde_json::Value::Array(inner) if !inner.is_empty() => {
                        out.push_str("-\n");
                        out.push_str(&pad);
                        out.push_str("  ");
                        write_yaml(item, indent + 2, out);
                    }
                    _ => {
                        out.push_str("- ");
                        write_yaml(item, indent + 2, out);
                    }
                }
            }
        }
        serde_json::Value::Object(map) => {
            if map.is_empty() {
                out.push_str("{}");
                return;
            }
            for (i, (k, v)) in map.iter().enumerate() {
                if i > 0 {
                    out.push('\n');
                    out.push_str(&pad);
                }
                write_yaml_kv(k, v, indent, out);
            }
        }
    }
}

fn write_yaml_kv(key: &str, value: &serde_json::Value, indent: usize, out: &mut String) {
    out.push_str(key);
    out.push(':');
    match value {
        serde_json::Value::Object(map) if !map.is_empty() => {
            out.push('\n');
            out.push_str(&" ".repeat(indent + 2));
            write_yaml(value, indent + 2, out);
        }
        serde_json::Value::Array(items) if !items.is_empty() => {
            out.push('\n');
            out.push_str(&" ".repeat(indent + 2));
            write_yaml(value, indent + 2, out);
        }
        serde_json::Value::String(s) if s.contains('\n') => {
            out.push_str(" |\n");
            let inner = " ".repeat(indent + 2);
            for (i, line) in s.lines().enumerate() {
                if i > 0 {
                    out.push('\n');
                }
                if !line.is_empty() {
                    out.push_str(&inner);
                    out.push_str(line);
                }
            }
        }
        _ => {
            out.push(' ');
            write_yaml(value, indent + 2, out);
        }
    }
}

fn write_yaml_string(s: &str, indent: usize, out: &mut String) {
    if s.contains('\n') {
        out.push_str("|\n");
        let inner = " ".repeat(indent + 2);
        for (i, line) in s.lines().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            if !line.is_empty() {
                out.push_str(&inner);
                out.push_str(line);
            }
        }
        return;
    }
    let needs_quotes = s.is_empty()
        || s.starts_with(char::is_whitespace)
        || s.ends_with(char::is_whitespace)
        || matches!(
            s,
            "true" | "false" | "null" | "~" | "yes" | "no" | "on" | "off"
        )
        || s.starts_with([
            '-', '?', ':', ',', '[', ']', '{', '}', '#', '&', '*', '!', '|', '>', '\'', '"', '%',
            '@', '`',
        ])
        || s.contains(": ")
        || s.contains(" #");
    if needs_quotes {
        out.push('"');
        for ch in s.chars() {
            match ch {
                '\\' => out.push_str("\\\\"),
                '"' => out.push_str("\\\""),
                '\t' => out.push_str("\\t"),
                '\r' => out.push_str("\\r"),
                c => out.push(c),
            }
        }
        out.push('"');
    } else {
        out.push_str(s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use x100_core::id::DriverId;
    use x100_core::time::Timestamp;

    fn entry(ms: u64, item: Item) -> Entry {
        Entry {
            at: Timestamp::from_millis(ms),
            driver: DriverId::from_u128(1),
            item,
        }
    }

    #[test]
    fn folds_thoughts_and_tool_calls_across_turns() {
        let mut feed = ActivityFeed::default();
        assert!(feed.push(&entry(1000, Item::TurnStarted)));
        assert!(feed.push(&entry(
            1100,
            Item::Text {
                text: "Looking at the files.".into(),
            }
        )));
        assert!(feed.push(&entry(
            1200,
            Item::ToolCall {
                call: "c1".into(),
                name: "read_file".into(),
                input: serde_json::json!({ "file_path": "src/main.rs" }),
            }
        )));
        assert!(feed.push(&entry(
            1300,
            Item::ToolResult {
                call: "c1".into(),
                output: "fn main() {}".into(),
                is_error: false,
            }
        )));
        assert!(feed.push(&entry(
            3500,
            Item::TurnEnded {
                how: x100_core::transcript::TurnEnd::Completed,
            }
        )));

        assert_eq!(feed.turns.len(), 1);
        let turn = &feed.turns[0];
        assert!(!turn.is_live());
        assert_eq!(turn.elapsed(), Duration::from_millis(2500));
        assert_eq!(turn.steps.len(), 2);
        assert_eq!(
            turn.steps[1],
            ActivityStep::Tool {
                at: Timestamp::from_millis(1200),
                call: "c1".into(),
                verb: "Read".into(),
                target: "src/main.rs".into(),
                command: None,
                description: None,
                input: "file_path: src/main.rs".into(),
                output: "fn main() {}".into(),
                done: true,
                error: None,
            }
        );
    }

    #[test]
    fn step_times_use_a_local_twelve_hour_clock() {
        let shown = format_step_time(Timestamp::from_millis(1_900_000_000_000));
        let (hour, minute_and_meridiem) = shown.split_once(':').expect("hour and minute");
        let hour = hour.parse::<u8>().expect("numeric hour");
        assert!(
            (1..=12).contains(&hour),
            "hour is not 12-hour form: {shown}"
        );
        assert!(
            minute_and_meridiem.ends_with(" am") || minute_and_meridiem.ends_with(" pm"),
            "time has no local meridiem: {shown}"
        );
    }

    #[test]
    fn command_with_description_uses_description_as_summary_and_keeps_command_separate() {
        let mut feed = ActivityFeed::default();
        feed.push(&entry(1000, Item::TurnStarted));
        feed.push(&entry(
            1100,
            Item::ToolCall {
                call: "c2".into(),
                name: "Bash".into(),
                input: serde_json::json!({
                    "command": "git log --oneline -3 main",
                    "description": "Check main branch commits and files"
                }),
            },
        ));
        let ActivityStep::Tool {
            verb,
            target,
            command,
            description,
            input,
            ..
        } = &feed.turns[0].steps[0]
        else {
            panic!("expected tool step");
        };
        assert_eq!(verb, "Run");
        assert_eq!(target, "Check main branch commits and files");
        assert_eq!(command.as_deref(), Some("git log --oneline -3 main"));
        assert_eq!(
            description.as_deref(),
            Some("Check main branch commits and files")
        );
        assert!(input.is_empty(), "extra yaml should be empty: {input}");
    }

    #[test]
    fn a_command_described_with_its_verb_reads_the_verb_once() {
        let mut feed = ActivityFeed::default();
        feed.push(&entry(1000, Item::TurnStarted));
        feed.push(&entry(
            1100,
            Item::ToolCall {
                call: "c1".into(),
                name: "Bash".into(),
                input: serde_json::json!({
                    "command": "python3 turns.py",
                    "description": "Run turns analysis script"
                }),
            },
        ));
        assert_eq!(
            current_action(&feed.turns[0]),
            (StepKind::Run, "Run turns analysis script".to_owned())
        );
    }

    #[test]
    fn a_failed_step_keeps_why_it_failed() {
        let mut feed = ActivityFeed::default();
        feed.push(&entry(1000, Item::TurnStarted));
        let call = |id: &str| {
            entry(
                1100,
                Item::ToolCall {
                    call: id.into(),
                    name: "read_log".into(),
                    input: serde_json::json!({}),
                },
            )
        };
        let error = |step: &ActivityStep| match step {
            ActivityStep::Tool { error, .. } => error.clone(),
            other => panic!("expected a tool step, got {other:?}"),
        };
        // The result says why.
        feed.push(&call("c1"));
        feed.push(&entry(
            1200,
            Item::ToolResult {
                call: "c1".into(),
                output: "no such log: x100d.log".into(),
                is_error: true,
            },
        ));
        // It streamed its output first: the result's reason is still kept.
        feed.push(&call("c2"));
        feed.push(&entry(
            1300,
            Item::ToolOutput {
                call: "c2".into(),
                chunk: "reading…".into(),
            },
        ));
        feed.push(&entry(
            1400,
            Item::ToolResult {
                call: "c2".into(),
                output: "permission denied".into(),
                is_error: true,
            },
        ));
        // It gave no reason at all.
        feed.push(&call("c3"));
        feed.push(&entry(
            1500,
            Item::ToolResult {
                call: "c3".into(),
                output: String::new(),
                is_error: true,
            },
        ));
        let steps = &feed.turns[0].steps;
        assert_eq!(error(&steps[0]).as_deref(), Some("no such log: x100d.log"));
        assert_eq!(error(&steps[1]).as_deref(), Some("permission denied"));
        assert_eq!(error(&steps[2]).as_deref(), Some(""));
        assert!(steps.iter().all(step_has_detail), "a failed step opens");
        assert_eq!(
            failure("no such log: x100d.log"),
            "Failed: no such log: x100d.log"
        );
        assert_eq!(failure(""), "Failed, and the tool gave no reason.");
    }

    #[test]
    fn yaml_formatting_replaces_json_for_inputs_and_outputs() {
        let input = serde_json::json!({
            "task": "tsk_01M87690R5CCS2V8FF3MACE9EA",
            "verdict": "accept",
            "notes": "line one\nline two"
        });
        assert_eq!(
            format_yaml(&input),
            "task: tsk_01M87690R5CCS2V8FF3MACE9EA\nverdict: accept\nnotes: |\n  line one\n  line two"
        );
        assert_eq!(
            format_output(r#"{"task":"tsk_1","merged":"abc123"}"#),
            "task: tsk_1\nmerged: abc123"
        );
        assert_eq!(
            format_output("plain stdout\nline 2"),
            "plain stdout\nline 2"
        );
    }

    #[test]
    fn the_current_line_names_the_running_tool_and_says_thinking_between_tools() {
        let mut feed = ActivityFeed::default();
        feed.push(&entry(1000, Item::TurnStarted));
        assert_eq!(
            current_action(&feed.turns[0]),
            (StepKind::Think, "Starting chief".to_owned())
        );
        feed.push(&entry(
            1100,
            Item::ToolCall {
                call: "c1".into(),
                name: "Read".into(),
                input: serde_json::json!({ "file_path": "crates/x/src/foo.rs" }),
            },
        ));
        assert_eq!(
            current_action(&feed.turns[0]),
            (StepKind::Read, "Read crates/x/src/foo.rs".to_owned())
        );
        feed.push(&entry(
            1200,
            Item::ToolResult {
                call: "c1".into(),
                output: "fn main() {}".into(),
                is_error: false,
            },
        ));
        assert_eq!(
            current_action(&feed.turns[0]),
            (StepKind::Think, "Thinking".to_owned())
        );
    }

    #[test]
    fn toggle_step_expands_only_the_clicked_step() {
        let mut feed = ActivityFeed::default();
        feed.push(&entry(1000, Item::TurnStarted));
        feed.push(&entry(
            1100,
            Item::Text {
                text: "First line\nSecond line".into(),
            },
        ));
        feed.push(&entry(
            1200,
            Item::ToolCall {
                call: "c1".into(),
                name: "review".into(),
                input: serde_json::json!({ "task": "tsk_1", "verdict": "accept" }),
            },
        ));
        feed.toggle(0);
        assert!(feed.turns[0].expanded);
        assert!(feed.turns[0].expanded_steps.is_empty());
        feed.toggle_step(0, 1);
        assert!(feed.turns[0].expanded_steps.contains(&1));
        assert!(!feed.turns[0].expanded_steps.contains(&0));
        feed.toggle_step(0, 1);
        assert!(feed.turns[0].expanded_steps.is_empty());
    }

    #[test]
    fn elapsed_formatting() {
        assert_eq!(format_elapsed(Duration::from_millis(400)), "");
        assert_eq!(format_elapsed(Duration::from_secs(14)), "14s");
        assert_eq!(format_elapsed(Duration::from_secs(60)), "1m");
        assert_eq!(format_elapsed(Duration::from_secs(84)), "1m 24s");
        assert_eq!(format_elapsed(Duration::from_secs(3660)), "1h 1m");
    }
}
