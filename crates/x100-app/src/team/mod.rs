//! The Team tab: a unified agent detail view focused on one agent (defaulting to the chief).
//!
//! Every level looks the same: the focused agent is shown centered in the middle over its direct
//! subagents, with its resizable terminal and reflection below (collapsed to a latest-thought
//! strip by default when the agent runs subagents). When focused on any sub-worker below the
//! chief, a clickable hierarchy of parent agents starting with the chief sits at the top as
//! breadcrumbs, allowing smooth transitions up or down the organisation.

use x100_client::output_log as log;
mod look;
mod output;
mod row;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, Bounds, Context, CursorStyle, DispatchPhase, Entity, Focusable, FontWeight,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, StyleRefinement,
    Subscription, Window, canvas, div, prelude::*, relative,
};
use x100_client::Change;
use x100_core::fold::{ProjectPart, ProjectState};
use x100_core::id::{AgentId, ProjectId};

pub use look::{LookPicker, LookTab};
pub use output::{AgentOutput, SegmentShown};
pub use row::{AgentHeader, AgentModel, AgentRow, RowEvent};

use crate::reflection::Reflection;
use crate::select;
use crate::session::{Session, SessionEvent};
use crate::{face, theme, widgets};

/// Default share of the split body height given to the expanded terminal section.
const DEFAULT_TERMINAL_SHARE: f32 = 0.45;
/// Minimum heights for the top team pane and bottom terminal pane while resizing, in pixels.
const MIN_TEAM_HEIGHT: f32 = 160.;
const MIN_TERMINAL_HEIGHT: f32 = 96.;
/// Dragging the divider below this distance from the bottom collapses the terminal to its strip.
const COLLAPSE_THRESHOLD: f32 = 64.;
/// Height of the collapsed bottom strip showing the agent's most recent thought.
const STRIP_HEIGHT: f32 = 34.;

pub struct TeamView {
    session: Entity<Session>,
    project: ProjectId,
    /// The agent the view is focused on; `None` is the chief.
    focus: Option<AgentId>,
    header: Option<Entity<AgentHeader>>,
    /// Every row made so far, kept so a row seen again keeps its entity.
    rows: HashMap<AgentId, Entity<AgentRow>>,
    /// The direct subagents listed under the focused agent.
    listed: Vec<AgentId>,
    output: Option<Entity<AgentOutput>>,
    _output_observer: Option<Subscription>,
    /// The agent's memories, skills and trials, under its output.
    reflection: Option<Entity<Reflection>>,
    /// User override for whether the bottom terminal pane is expanded; `None` uses the default
    /// (collapsed to the latest-thought strip when the agent has subagents, expanded otherwise).
    terminal_open: Option<bool>,
    /// Fraction of the split body height given to the bottom terminal pane when expanded.
    terminal_share: f32,
    resizing_terminal: Rc<Cell<bool>>,
    split_bounds: Rc<RefCell<Bounds<Pixels>>>,
    /// The popover that changes the focused agent's look, while it is open.
    picker: Option<(Entity<LookPicker>, Subscription)>,
    /// Pending request from clicking the focused agent's face to open the look picker on next render.
    want_picker: bool,
    _subscriptions: Vec<Subscription>,
}

impl TeamView {
    pub fn new(session: Entity<Session>, project: ProjectId, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| {
            if let SessionEvent::Changed(change) = event {
                this.changed(change, cx);
            }
        });
        let mut view = Self {
            session,
            project,
            focus: None,
            header: None,
            rows: HashMap::new(),
            listed: Vec::new(),
            output: None,
            _output_observer: None,
            reflection: None,
            terminal_open: None,
            terminal_share: DEFAULT_TERMINAL_SHARE,
            resizing_terminal: Rc::new(Cell::new(false)),
            split_bounds: Rc::new(RefCell::new(Bounds::default())),
            picker: None,
            want_picker: false,
            _subscriptions: vec![subscription],
        };
        view.relist(cx);
        view
    }

    /// The agent the view is focused on, or `None` for the chief.
    pub fn focus(&self) -> Option<AgentId> {
        self.focus
    }

    /// The agent the view is focused on, as its header shows it.
    pub fn header(&self) -> Option<Entity<AgentHeader>> {
        self.header.clone()
    }

    /// Whether the view is focused on an agent below the chief (so parent breadcrumbs are shown).
    pub fn drilled(&self) -> bool {
        self.focus.is_some()
    }

    /// Whether the bottom terminal pane is currently expanded.
    pub fn terminal_open(&self) -> bool {
        self.terminal_open.unwrap_or(self.listed.is_empty())
    }

    /// Expands or collapses the bottom terminal pane.
    pub fn set_terminal_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.terminal_open = Some(open);
        if !open {
            self.resizing_terminal.set(false);
        }
        cx.notify();
    }

    /// Toggles the bottom terminal pane between expanded and its collapsed thought strip.
    pub fn toggle_terminal(&mut self, cx: &mut Context<Self>) {
        let next = !self.terminal_open();
        self.set_terminal_open(next, cx);
    }

    /// Fraction of the split body height currently given to the expanded terminal pane.
    pub fn terminal_share(&self) -> f32 {
        self.terminal_share
    }

    /// The rows listed now, in order.
    pub fn rows(&self) -> Vec<Entity<AgentRow>> {
        self.listed.iter().map(|a| self.rows[a].clone()).collect()
    }

    pub fn output(&self) -> Option<Entity<AgentOutput>> {
        self.output.clone()
    }

    pub fn reflection(&self) -> Option<Entity<Reflection>> {
        self.reflection.clone()
    }

    pub fn picker(&self) -> Option<Entity<LookPicker>> {
        self.picker.as_ref().map(|(p, _)| p.clone())
    }

    /// Opens the popover that changes the focused agent's look, anchored to its face, and gives it
    /// the keyboard so Escape closes it. A retired agent's look no longer changes.
    pub fn pick_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(header) = &self.header else { return };
        let (agent, retired) = {
            let h = header.read(cx);
            (h.agent(), h.shown().is_none_or(|m| m.retired))
        };
        if retired {
            return;
        }
        let picker = cx.new(|cx| LookPicker::new(self.session.clone(), self.project, agent, cx));
        let closed = cx.subscribe(&picker, |this, _, _: &gpui::DismissEvent, cx| {
            this.picker = None;
            cx.notify();
        });
        window.focus(&picker.focus_handle(cx), cx);
        self.picker = Some((picker, closed));
        cx.notify();
    }

    /// Opens an agent, or the chief for `None`.
    pub fn open(&mut self, agent: Option<AgentId>, cx: &mut Context<Self>) {
        let ceo = self.state(cx, |s| s.project().map(|p| p.ceo)).flatten();
        // Normalise focusing the chief back to `None` so breadcrumbs never show above the chief.
        let normalized = agent.filter(|a| Some(*a) != ceo);
        self.picker = None;
        self.want_picker = false;
        self.focus = normalized;
        self.terminal_open = None;
        self.resizing_terminal.set(false);
        self.header = None;
        self.output = None;
        self._output_observer = None;
        self.reflection = None;
        self.relist(cx);
        cx.notify();
    }

    fn resize_terminal_to(&mut self, y: Pixels, cx: &mut Context<Self>) {
        let bounds = *self.split_bounds.borrow();
        let height = f32::from(bounds.size.height);
        if height <= 0. {
            return;
        }
        let bottom_px = f32::from(bounds.bottom() - y);
        if bottom_px < COLLAPSE_THRESHOLD {
            if self.terminal_open() {
                self.terminal_open = Some(false);
                cx.notify();
            }
            return;
        }
        let min_share = (MIN_TERMINAL_HEIGHT / height).clamp(0.15, 0.5);
        let max_share = (1. - MIN_TEAM_HEIGHT / height).clamp(min_share, 0.85);
        let share = (bottom_px / height).clamp(min_share, max_share);
        let opened = !self.terminal_open();
        self.terminal_open = Some(true);
        if opened || (share - self.terminal_share).abs() > 1e-4 {
            self.terminal_share = share;
            cx.notify();
        }
    }

    fn on_divider_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        select::clear(window, cx);
        cx.stop_propagation();
        if event.click_count >= 2 {
            self.resizing_terminal.set(false);
            self.terminal_share = DEFAULT_TERMINAL_SHARE;
            self.terminal_open = Some(true);
            cx.notify();
            return;
        }
        self.resizing_terminal.set(true);
        self.resize_terminal_to(event.position.y, cx);
        cx.notify();
    }

    fn state<R>(&self, cx: &Context<Self>, f: impl FnOnce(&ProjectState) -> R) -> Option<R> {
        self.session.read(cx).project(self.project, |p, _| f(p))
    }

    /// Works out what is listed now, making views for anything new. Returns whether that changed.
    fn relist(&mut self, cx: &mut Context<Self>) -> bool {
        let focus = self.focus;
        let Some((agent, children)) = self
            .state(cx, |p| {
                let agent = focus.or_else(|| p.project().map(|pr| pr.ceo))?;
                // Agents that joined together, such as a team formed at once, are listed by
                // name, so the order does not depend on their ids.
                let mut children = p.children(agent);
                children.sort_by_key(|a| p.agent(*a).map(|r| (r.joined, r.role.clone())));
                Some((agent, children))
            })
            .flatten()
        else {
            return false;
        };
        let session = self.session.clone();
        let project = self.project;
        if self
            .header
            .as_ref()
            .is_none_or(|h| h.read(cx).agent() != agent)
        {
            let header = cx.new(|cx| AgentHeader::new(session.clone(), project, agent, cx));
            self._subscriptions
                .push(cx.subscribe(&header, |this, _, event, cx| match event {
                    RowEvent::Open(agent) => this.open(Some(*agent), cx),
                    RowEvent::PickLook => {
                        this.want_picker = true;
                        cx.notify();
                    }
                }));
            self.header = Some(header);
        }
        for child in &children {
            if let Some(row) = self.rows.get(child) {
                // Listed again after a while: it may have missed changes.
                if !self.listed.contains(child) {
                    row.update(cx, |r, cx| r.refresh(cx));
                }
            } else {
                let row = cx.new(|cx| AgentRow::new(session.clone(), project, *child, cx));
                self._subscriptions
                    .push(cx.subscribe(&row, |this, _, event, cx| {
                        if let RowEvent::Open(agent) = event {
                            this.open(Some(*agent), cx);
                        }
                    }));
                self.rows.insert(*child, row);
            }
        }
        // Keep the focused agent's terminal and reflection live so the collapsed strip always
        // reflects its latest thought and expanding it is instant.
        if self
            .output
            .as_ref()
            .is_none_or(|o| o.read(cx).agent() != agent)
        {
            let reflection = session.clone();
            let output = cx.new(|cx| AgentOutput::new(session, project, agent, cx));
            let observer = cx.observe(&output, |_, _, cx| cx.notify());
            self.output = Some(output);
            self._output_observer = Some(observer);
            self.reflection = Some(cx.new(|cx| Reflection::new(reflection, project, agent, cx)));
        }
        let changed = children != self.listed;
        self.listed = children;
        changed
    }

    fn changed(&mut self, change: &Change, cx: &mut Context<Self>) {
        let ours = match change {
            Change::Project { project, changes } => {
                *project == self.project && changes.parts.contains(&ProjectPart::Team)
            }
            // Harness and machine names, or everything after a new snapshot.
            Change::Reset | Change::Daemon(_) => true,
            Change::Connection { .. } => false,
        };
        if !ours {
            return;
        }
        for agent in &self.listed {
            self.rows[agent].update(cx, |r, cx| r.refresh(cx));
        }
        if let Some(header) = &self.header {
            header.update(cx, |h, cx| h.refresh(cx));
        }
        if self.relist(cx) {
            cx.notify();
        }
    }

    /// Breadcrumb bar at the top when focused on any sub-worker: parent agents from chief down
    /// to the focused agent's direct parent, each clickable to transition focus.
    fn breadcrumbs(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let focus = self.focus?;
        let above = self
            .state(cx, |p| {
                let mut trail = p.trail(focus);
                trail.pop();
                trail
                    .into_iter()
                    .filter_map(|a| {
                        let r = p.agent(a)?;
                        Some((a, r.role.clone(), r.appearance))
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if above.is_empty() {
            return None;
        }
        let current_name = self
            .header
            .as_ref()
            .and_then(|h| h.read(cx).shown().map(|m| m.name.clone()));

        let mut bar = div()
            .debug_selector(|| "team-breadcrumbs".into())
            .flex_none()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(crate::theme::px(4.))
            .px(crate::theme::px(16.))
            .py(crate::theme::px(10.))
            .text_size(crate::theme::px(theme::SMALL))
            .text_color(theme::dim());

        for (i, (agent, role, look)) in above.into_iter().enumerate() {
            if i > 0 {
                bar = bar.child("\u{203a}");
            }
            // Chief is index 0, so clicking it opens the root (`None`).
            let target = (i > 0).then_some(agent);
            bar = bar.child(
                widgets::clickable(("crumb", i))
                    .debug_selector(move || format!("crumb-{i}"))
                    .px(crate::theme::px(7.))
                    .py(crate::theme::px(3.))
                    .rounded(crate::theme::px(6.))
                    .on_click(cx.listener(move |this, _, _, cx| this.open(target, cx)))
                    .flex()
                    .items_center()
                    .gap(crate::theme::px(5.))
                    .child(face::face(14., look))
                    .child(role),
            );
        }

        if let Some(name) = current_name {
            bar = bar.child("\u{203a}").child(
                div()
                    .px(crate::theme::px(6.))
                    .py(crate::theme::px(3.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text())
                    .child(select::label(name)),
            );
        }

        Some(bar.into_any_element())
    }

    /// The rows of direct subagents under the focused agent, each opening that subagent.
    fn rows_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let names: Vec<String> = self
            .state(cx, |p| {
                self.listed
                    .iter()
                    .map(|a| p.agent(*a).map_or_else(String::new, |r| r.role.clone()))
                    .collect()
            })
            .unwrap_or_default();
        div()
            .w_full()
            .max_w(crate::theme::px(460.))
            .flex()
            .flex_col()
            .gap(crate::theme::px(8.))
            .children(self.listed.iter().zip(names).map(|(agent, name)| {
                // The wrapper is part of this view, so tests find a row by name even while the
                // row itself is reused from its cache.
                div()
                    .w_full()
                    .debug_selector(move || format!("agent-{name}"))
                    .child(
                        self.rows[agent].clone().cached(
                            StyleRefinement::default()
                                .w_full()
                                .h(crate::theme::px(row::ROW_HEIGHT)),
                        ),
                    )
            }))
            .into_any_element()
    }

    /// The centered focused-agent detail pane: large focused agent face & status in the middle,
    /// followed by its direct subagents (if any). Identical for chief and sub-workers.
    fn team_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        let picker = self.picker.as_ref().map(|(p, _)| p.clone());
        div()
            .id("top-level-agents")
            .debug_selector(|| "agent-detail-pane".into())
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(crate::theme::px(18.))
            .px(crate::theme::px(16.))
            .py(crate::theme::px(14.))
            .children(self.header.clone().map(|h| {
                div()
                    .relative()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(h)
                    .children(picker.map(|p| {
                        div()
                            .absolute()
                            .top(crate::theme::px(88.))
                            .child(gpui::deferred(
                                gpui::anchored()
                                    .snap_to_window_with_margin(crate::theme::px(8.))
                                    .child(p),
                            ))
                    }))
            }))
            .when(!self.listed.is_empty(), |d| d.child(self.rows_list(cx)))
            .into_any_element()
    }

    /// The clickable strip at the top of the bottom terminal section (and its entire collapsed
    /// state), showing the agent's most recent thought and an expand/collapse chevron.
    fn terminal_strip(&self, open: bool, cx: &mut Context<Self>) -> AnyElement {
        let thought = self
            .output
            .as_ref()
            .and_then(|o| o.read(cx).latest_thought().map(str::to_owned));
        let has_thought = thought.is_some();
        let summary = thought.unwrap_or_else(|| "No thoughts yet".to_owned());
        widgets::clickable("terminal-strip")
            .debug_selector(|| "terminal-strip".into())
            .flex_none()
            .h(crate::theme::px(STRIP_HEIGHT))
            .w_full()
            .px(crate::theme::px(14.))
            .bg(theme::raised())
            .flex()
            .items_center()
            .gap(crate::theme::px(8.))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_terminal(cx)))
            .child(
                div()
                    .flex_none()
                    .text_size(crate::theme::px(theme::TINY))
                    .child("\u{25cc}"),
            )
            .child(
                div()
                    .debug_selector(|| "terminal-latest-thought".into())
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(crate::theme::px(theme::SMALL))
                    .when(!has_thought, |d| d.text_color(theme::body()))
                    .child(select::label(summary)),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(crate::theme::px(theme::TINY))
                    .child(if open { "\u{25be}" } else { "\u{25b4}" }),
            )
            .into_any_element()
    }

    /// The bottom terminal and reflection column, taking `self.terminal_share` of the split body.
    fn terminal_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(output) = self.output.clone() else {
            return div().into_any_element();
        };
        div()
            .debug_selector(|| "drill-output".into())
            .w_full()
            .flex_none()
            .h(relative(self.terminal_share))
            .flex()
            .flex_col()
            .bg(gpui::rgb(crate::term::BACKGROUND))
            .child(self.terminal_strip(true, cx))
            .child(
                div()
                    .debug_selector(|| "drill-own-output".into())
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(output),
            )
            // A skill can run to pages, so its share is bounded and scrolls; the output above
            // keeps the rest.
            .children(self.reflection.clone().map(|r| {
                div()
                    .id("drill-reflection")
                    .debug_selector(|| "drill-reflection".into())
                    .flex_none()
                    .w_full()
                    .max_h(relative(0.4))
                    .bg(theme::bg())
                    .px(crate::theme::px(16.))
                    .py(crate::theme::px(8.))
                    .overflow_y_scroll()
                    .child(r)
            }))
            .into_any_element()
    }

    /// Two-section vertical split with the focused agent detail on top and its terminal on the
    /// bottom, resizable by dragging between them.
    fn split_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let open = self.terminal_open();
        let split_bounds = self.split_bounds.clone();
        let resizing = self.resizing_terminal.clone();
        let is_resizing = resizing.get();
        let team_entity = cx.entity();
        let handle = if open {
            div()
                .id("terminal-resize-handle")
                .debug_selector(|| "terminal-resize-handle".into())
                .group("terminal-resize")
                .absolute()
                .left_0()
                .right_0()
                .top(relative(1. - self.terminal_share))
                .mt(crate::theme::px(-4.))
                .h(crate::theme::px(8.))
                .cursor(CursorStyle::ResizeRow)
                .flex()
                .items_center()
                .on_mouse_down(MouseButton::Left, cx.listener(Self::on_divider_down))
                .child(
                    div()
                        .h(crate::theme::px(2.))
                        .w_full()
                        .when(is_resizing, |d| d.bg(theme::muted()))
                        .group_hover("terminal-resize", |s| s.bg(gpui::rgba(0xffffff44))),
                )
        } else {
            div()
                .id("terminal-resize-handle")
                .debug_selector(|| "terminal-resize-handle".into())
                .group("terminal-resize")
                .absolute()
                .left_0()
                .right_0()
                .bottom(crate::theme::px(STRIP_HEIGHT - 4.))
                .h(crate::theme::px(8.))
                .cursor(CursorStyle::ResizeRow)
                .flex()
                .items_center()
                .on_mouse_down(MouseButton::Left, cx.listener(Self::on_divider_down))
                .child(
                    div()
                        .h(crate::theme::px(2.))
                        .w_full()
                        .when(is_resizing, |d| d.bg(theme::muted()))
                        .group_hover("terminal-resize", |s| s.bg(gpui::rgba(0xffffff44))),
                )
        };
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(self.team_pane(cx))
            .child(if open {
                self.terminal_pane(cx)
            } else {
                self.terminal_strip(false, cx)
            })
            // Tracks split bounds and window-wide pointer drags so fast drags never drop.
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| {
                        *split_bounds.borrow_mut() = bounds;
                        let entity = team_entity.clone();
                        let active = resizing.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                            if phase != DispatchPhase::Bubble || !active.get() {
                                return;
                            }
                            if event.pressed_button == Some(MouseButton::Left) {
                                entity.update(cx, |this, cx| {
                                    this.resize_terminal_to(event.position.y, cx);
                                });
                            } else {
                                active.set(false);
                                entity.update(cx, |_, cx| cx.notify());
                            }
                        });
                        let entity = team_entity.clone();
                        let active = resizing.clone();
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                            if phase == DispatchPhase::Bubble
                                && event.button == MouseButton::Left
                                && active.replace(false)
                            {
                                entity.update(cx, |_, cx| cx.notify());
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
            .child(handle)
            .into_any_element()
    }
}

impl Render for TeamView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.want_picker {
            self.want_picker = false;
            self.pick_look(window, cx);
        }
        let crumbs = self.breadcrumbs(cx);
        let body = self.split_body(cx);
        div()
            .id("team")
            .size_full()
            .flex()
            .flex_col()
            .children(crumbs)
            .child(div().flex_1().min_h_0().child(body))
    }
}
