//! The Tasks tab: the task tree as a living roadmap. It opens on what is being worked on now and
//! what is planned next; finished work can be toggled in place from the filter icon in the Task
//! header cell. Any branch collapses and opens, and a collapsed one says what under it needs the
//! builder. Clicking a task opens its detail view across the full panel.
//!
//! The rows are worked out by `x100_client::roadmap`. Each is a cached view of its own, so one
//! task changing redraws that row alone, and the list lays out only the rows in view.

use std::collections::HashMap;
use std::time::Duration;

use gpui::{
    Bounds, BoxShadow, Context, Entity, EventEmitter, FontWeight, PathBuilder, Pixels, Rgba,
    SharedString, StyleRefinement, Subscription, UniformListScrollHandle, Window, canvas, div,
    point, prelude::*, uniform_list,
};
use x100_client::Change;
use x100_client::roadmap::{Folding, Roadmap, Row, Status};
use x100_core::comment::Target;
use x100_core::fold::{ProjectPart, Record};
use x100_core::id::{ProjectId, TaskId};
use x100_core::spec::SpecKind;
use x100_core::task::Phase;

use crate::review::{ReviewEvent, ReviewView};
use crate::select;
use crate::session::{Session, SessionEvent};
use crate::thread::{ThreadEvent, ThreadView};
use crate::{face, theme, widgets};

pub const ROW_HEIGHT: f32 = 52.;
/// How far each level of the tree is set in.
const INDENT: f32 = 18.;
const WORKERS_W: f32 = 140.;
const STATUS_W: f32 = 130.;

pub(crate) fn status_colour(status: Status) -> Rgba {
    match status {
        Status::NewIdea | Status::Discarded => theme::muted(),
        Status::InProgress => theme::ask(),
        Status::Stopped => theme::ask(),
        Status::InReview { failed: false } => gpui::rgb(0xb79df5),
        Status::InReview { failed: true } | Status::Failed => theme::error(),
        Status::Promoting => theme::link(),
        Status::Done => theme::live(),
    }
}

/// Events the Tasks tab emits to [`crate::tabs::MainPanel`].
pub enum TasksEvent {
    OpenSpec {
        spec: SpecKind,
        section: Option<String>,
        item: Option<String>,
    },
    /// An id a comment names was clicked.
    OpenRef(crate::markdown::Ref),
}

/// What a row asks of the tab.
pub enum RowEvent {
    /// Collapse its branch, or open it.
    Toggle(TaskId),
    /// Open its detail view.
    Open(TaskId),
}

struct HoverTip(SharedString);

impl Render for HoverTip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(crate::theme::px(9.))
            .py(crate::theme::px(5.))
            .rounded(crate::theme::px(7.))
            .bg(theme::raised())
            .shadow(vec![BoxShadow {
                color: gpui::hsla(0., 0., 0., 0.55),
                offset: point(crate::theme::px(0.), crate::theme::px(4.)),
                blur_radius: crate::theme::px(14.),
                spread_radius: crate::theme::px(0.),
                inset: false,
            }])
            .text_size(crate::theme::px(theme::TINY))
            .text_color(theme::body())
            .child(self.0.clone())
    }
}

/// Crisp funnel filter icon drawn with vector paths.
fn filter_icon(active: bool) -> impl IntoElement {
    let colour = if active { theme::text() } else { theme::dim() };
    div().flex_none().size(crate::theme::px(13.)).child(
        canvas(
            |_, _, _| (),
            move |bounds: Bounds<Pixels>, (), window, _| {
                let s = f32::from(bounds.size.width.min(bounds.size.height));
                let o = bounds.origin;
                let pts = [
                    point(
                        o.x + crate::theme::px(s * 0.12),
                        o.y + crate::theme::px(s * 0.18),
                    ),
                    point(
                        o.x + crate::theme::px(s * 0.88),
                        o.y + crate::theme::px(s * 0.18),
                    ),
                    point(
                        o.x + crate::theme::px(s * 0.58),
                        o.y + crate::theme::px(s * 0.54),
                    ),
                    point(
                        o.x + crate::theme::px(s * 0.58),
                        o.y + crate::theme::px(s * 0.86),
                    ),
                    point(
                        o.x + crate::theme::px(s * 0.42),
                        o.y + crate::theme::px(s * 0.78),
                    ),
                    point(
                        o.x + crate::theme::px(s * 0.42),
                        o.y + crate::theme::px(s * 0.54),
                    ),
                ];
                let mut builder = PathBuilder::stroke(crate::theme::px(1.2));
                builder.add_polygon(&pts, true);
                if let Ok(path) = builder.build() {
                    window.paint_path(path, colour);
                }
            },
        )
        .size_full(),
    )
}

/// One task. Redraws only when what it shows has changed.
pub struct TaskRow {
    id: TaskId,
    renders: usize,
    model: Option<Row>,
    /// Its detail thread is open.
    open: bool,
}

impl EventEmitter<RowEvent> for TaskRow {}

impl TaskRow {
    fn set(&mut self, row: Row, open: bool, cx: &mut Context<Self>) {
        if self.model.as_ref() != Some(&row) || self.open != open {
            self.model = Some(row);
            self.open = open;
            cx.notify();
        }
    }

    pub fn id(&self) -> TaskId {
        self.id
    }

    pub fn renders(&self) -> usize {
        self.renders
    }

    pub fn shown(&self) -> Option<&Row> {
        self.model.as_ref()
    }
}

/// The task, its assigned workers, and its status.
fn columns(
    task: impl IntoElement,
    workers: impl IntoElement,
    status: impl IntoElement,
) -> gpui::Div {
    div()
        .w_full()
        .flex()
        .items_center()
        .gap(crate::theme::px(12.))
        .px(crate::theme::px(16.))
        .child(div().flex_1().min_w_0().child(task))
        .child(
            div()
                .flex_none()
                .w(crate::theme::px(WORKERS_W))
                .child(workers),
        )
        .child(
            div()
                .flex_none()
                .w(crate::theme::px(STATUS_W))
                .child(status),
        )
}

impl Render for TaskRow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        let Some(m) = self.model.clone() else {
            return div().into_any_element();
        };
        let (id, number) = (m.id, m.number);
        let finished = m.branch == Phase::Done;
        let chevron = match m.below {
            Some(_) => widgets::clickable(("task-fold", number))
                .flex_none()
                .w(crate::theme::px(14.))
                .text_size(crate::theme::px(theme::TEXT))
                .debug_selector(move || format!("task-fold-{number}"))
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(RowEvent::Toggle(id));
                }))
                .child(if m.collapsed { "\u{25b8}" } else { "\u{25be}" })
                .into_any_element(),
            None => div()
                .flex_none()
                .w(crate::theme::px(14.))
                .into_any_element(),
        };
        let mut about = vec![m.code(), m.level.label().to_owned()];
        if !m.serves.is_empty() {
            about.push(m.serves.join(", "));
        }
        if m.raised_by != "-" {
            about.push(format!("raised by {}", m.raised_by));
        }
        if !m.signals.is_empty() {
            about.push(m.signals.join(", "));
        }
        match m.comments {
            0 => {}
            1 => about.push("1 comment".into()),
            n => about.push(format!("{n} comments")),
        }
        // The chevron sits on the title's line.
        let task = div()
            .flex()
            .items_start()
            .min_w_0()
            .child(
                div()
                    .flex_none()
                    .w(crate::theme::px(INDENT * m.depth as f32)),
            )
            .child(chevron)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(crate::theme::px(7.))
                            .text_size(crate::theme::px(theme::TEXT))
                            .text_color(if finished {
                                theme::muted()
                            } else {
                                theme::text()
                            })
                            .when(m.depth == 0, |d| d.font_weight(FontWeight::MEDIUM))
                            .when(m.live, |d| d.child(widgets::dot(7., theme::live())))
                            // A long title, such as a brief's first line, stops at its column.
                            .child(
                                div()
                                    .min_w_0()
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(select::label(m.title.clone())),
                            )
                            .children(m.needs_words().map(|w| {
                                div()
                                    .flex_none()
                                    .debug_selector(move || format!("task-needs-{number}"))
                                    .px(crate::theme::px(7.))
                                    .rounded_full()
                                    .bg(theme::raised())
                                    .text_size(crate::theme::px(theme::TINY))
                                    .text_color(theme::ask())
                                    .child(select::label(w))
                            })),
                    )
                    .child(
                        div()
                            .text_size(crate::theme::px(theme::TINY))
                            .text_color(theme::dim())
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .debug_selector(move || format!("task-signals-{number}"))
                            .child(select::label(about.join(" \u{b7} "))),
                    ),
            );
        let max_shown = 4usize;
        let overflow = m.workers.len().saturating_sub(max_shown);
        let workers = div()
            .flex()
            .items_center()
            .gap(crate::theme::px(5.))
            .debug_selector(move || format!("task-workers-{number}"))
            .children(m.workers.iter().take(max_shown).enumerate().map(|(wi, w)| {
                let role: SharedString = w.role.clone().into();
                div()
                    .id(("task-worker", number * 16 + wi))
                    .flex_none()
                    .tooltip_show_delay(Duration::from_millis(160))
                    .tooltip(move |_, cx| cx.new(|_| HoverTip(role.clone())).into())
                    .child(face::face(22., w.appearance))
            }))
            .when(overflow > 0, |d| {
                d.child(
                    div()
                        .text_size(crate::theme::px(theme::TINY))
                        .text_color(theme::muted())
                        .child(format!("+{overflow}")),
                )
            });
        let status = div()
            .flex()
            .items_center()
            .gap(crate::theme::px(6.))
            .text_size(crate::theme::px(theme::SMALL))
            .text_color(status_colour(m.status))
            .child(widgets::dot(7., status_colour(m.status)))
            .child(select::label(m.status.label()));
        columns(task, workers, status)
            .id(("task", number))
            .debug_selector(move || format!("task-row-{number}"))
            .h(crate::theme::px(ROW_HEIGHT))
            .cursor_pointer()
            .when(self.open, |d| d.bg(theme::selected()))
            .hover(|s| s.bg(theme::hover()))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(RowEvent::Open(id))))
            .into_any_element()
    }
}

pub struct TasksView {
    session: Entity<Session>,
    project: ProjectId,
    folding: Folding,
    finished: Option<String>,
    rows: HashMap<TaskId, (Entity<TaskRow>, Subscription)>,
    listed: Vec<TaskId>,
    thread: Option<(Entity<ThreadView>, Subscription)>,
    /// A merge under review, in place of the tree and the thread.
    review: Option<(Entity<ReviewView>, Subscription)>,
    scroll: UniformListScrollHandle,
    /// Rows laid out in the last frame.
    laid: usize,
    /// The state changed since the rows were worked out. They are worked out again once, when
    /// the tab is next drawn, however many events came between.
    stale: bool,
    _subscription: Subscription,
}

impl EventEmitter<TasksEvent> for TasksView {}

impl TasksView {
    pub fn new(session: Entity<Session>, project: ProjectId, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| {
            let ours = match event {
                SessionEvent::Changed(Change::Project { project, changes }) => {
                    *project == this.project
                        && (changes.parts.contains(&ProjectPart::Tasks)
                            || changes.parts.contains(&ProjectPart::Team)
                            || changes.parts.contains(&ProjectPart::Looks)
                            || changes.parts.contains(&ProjectPart::HeldActions)
                            || changes.parts.contains(&ProjectPart::Chat)
                            || changes.records.iter().any(|r| matches!(r, Record::Task(_))))
                }
                SessionEvent::Changed(Change::Reset) => true,
                _ => false,
            };
            if ours {
                this.stale = true;
                cx.notify();
            }
        });
        let mut view = Self {
            session,
            project,
            folding: Folding::default(),
            finished: None,
            rows: HashMap::new(),
            listed: Vec::new(),
            thread: None,
            review: None,
            scroll: UniformListScrollHandle::new(),
            laid: 0,
            stale: false,
            _subscription: subscription,
        };
        view.refresh(cx);
        view
    }

    /// The rows shown, in order.
    pub fn rows(&self) -> Vec<Entity<TaskRow>> {
        self.listed.iter().map(|t| self.rows[t].0.clone()).collect()
    }

    /// The words on the control for finished work: `None` when there is none.
    pub fn finished_words(&self) -> Option<&str> {
        self.finished.as_deref()
    }

    pub fn thread(&self) -> Option<&Entity<ThreadView>> {
        self.thread.as_ref().map(|(t, _)| t)
    }

    pub fn review(&self) -> Option<&Entity<ReviewView>> {
        self.review.as_ref().map(|(r, _)| r)
    }

    /// Opens the review of `task`'s merge in place of the tree.
    pub fn open_review(&mut self, task: TaskId, cx: &mut Context<Self>) {
        let (session, project) = (self.session.clone(), self.project);
        let view = cx.new(|cx| ReviewView::new(session, project, task, cx));
        let sub = cx.subscribe(&view, |this, _, event, cx| match event {
            ReviewEvent::Close => {
                this.review = None;
                cx.notify();
            }
            ReviewEvent::OpenRef(found) => cx.emit(TasksEvent::OpenRef(*found)),
        });
        self.review = Some((view, sub));
        cx.notify();
    }

    /// Rows laid out in the last frame.
    pub fn laid_out(&self) -> usize {
        self.laid
    }

    pub fn toggle_finished(&mut self, cx: &mut Context<Self>) {
        self.folding.finished = !self.folding.finished;
        self.refresh(cx);
    }

    pub fn toggle(&mut self, task: TaskId, cx: &mut Context<Self>) {
        self.folding.toggle(task);
        self.refresh(cx);
    }

    /// Opens a task's detail thread across the panel, or closes it when it is already open.
    pub fn open(&mut self, task: TaskId, cx: &mut Context<Self>) {
        self.open_target(Target::Task(task), cx);
    }

    /// Ensures a specific task's detail thread is open (used when transitioning from a Spec).
    pub fn open_task(&mut self, task: TaskId, cx: &mut Context<Self>) {
        self.show_thread(Target::Task(task), cx);
    }

    /// Ensures a task's or a file's thread is open, leaving it open if it already is.
    pub fn show_thread(&mut self, on: Target, cx: &mut Context<Self>) {
        if self.thread().is_some_and(|t| t.read(cx).on() == on) {
            return;
        }
        self.review = None;
        self.open_target(on, cx);
    }

    fn open_target(&mut self, on: Target, cx: &mut Context<Self>) {
        if self.thread().is_some_and(|t| t.read(cx).on() == on) {
            self.thread = None;
        } else {
            let (session, project) = (self.session.clone(), self.project);
            let view = cx.new(|cx| ThreadView::new(session, project, on, cx));
            let sub = cx.subscribe(&view, |this, _, event, cx| match event {
                ThreadEvent::Close => {
                    this.thread = None;
                    this.refresh(cx);
                }
                ThreadEvent::Open(on) => this.open_target(on.clone(), cx),
                ThreadEvent::OpenSpec {
                    spec,
                    section,
                    item,
                } => cx.emit(TasksEvent::OpenSpec {
                    spec: *spec,
                    section: section.clone(),
                    item: item.clone(),
                }),
                ThreadEvent::OpenTask(task) => this.open_task(*task, cx),
                ThreadEvent::Review(task) => this.open_review(*task, cx),
                ThreadEvent::OpenRef(found) => cx.emit(TasksEvent::OpenRef(*found)),
            });
            self.thread = Some((view, sub));
        }
        self.refresh(cx);
        cx.notify();
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let folding = self.folding.clone();
        let map = self
            .session
            .read(cx)
            .project(self.project, |p, _| Roadmap::read(p, &folding))
            .unwrap_or_default();
        let open = match self.thread().map(|t| t.read(cx).on()) {
            Some(Target::Task(t)) => Some(t),
            _ => None,
        };
        let ids: Vec<TaskId> = map.rows.iter().map(|r| r.id).collect();
        let finished = map.finished_words();
        for row in map.rows {
            let id = row.id;
            self.rows.entry(id).or_insert_with(|| {
                let entity = cx.new(|_| TaskRow {
                    id,
                    renders: 0,
                    model: None,
                    open: false,
                });
                let sub = cx.subscribe(&entity, |this, _, event, cx| match event {
                    RowEvent::Toggle(t) => this.toggle(*t, cx),
                    RowEvent::Open(t) => this.open(*t, cx),
                });
                (entity, sub)
            });
            self.rows[&id]
                .0
                .update(cx, |r, cx| r.set(row, open == Some(id), cx));
        }
        if ids != self.listed || finished != self.finished {
            self.listed = ids;
            self.finished = finished;
            cx.notify();
        }
    }
}

impl Render for TasksView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.stale) {
            self.refresh(cx);
        }
        if let Some(review) = self.review() {
            return div().size_full().child(review.clone()).into_any_element();
        }
        if let Some(thread) = self.thread() {
            return div().size_full().child(thread.clone()).into_any_element();
        }
        let head = |t: &'static str| {
            div()
                .text_size(crate::theme::px(theme::TINY))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::dim())
                .child(t.to_uppercase())
        };
        let count = self.listed.len();
        let tree = if count == 0 {
            div()
                .p(crate::theme::px(24.))
                .text_size(crate::theme::px(theme::TEXT))
                .text_color(theme::dim())
                .child(if self.finished.is_some() {
                    "Nothing is in progress or planned."
                } else {
                    "No tasks yet. The chief plans them once it has a brief."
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
                                this.rows[id].0.clone().cached(
                                    StyleRefinement::default()
                                        .w_full()
                                        .h(crate::theme::px(ROW_HEIGHT)),
                                ),
                            )
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.scroll)
            .size_full()
            .into_any_element()
        };
        let tip: SharedString = match (&self.finished, self.folding.finished) {
            (Some(words), false) => format!("{words}. Click to show finished tasks.").into(),
            (Some(words), true) => format!("{words}. Click to hide finished tasks.").into(),
            (None, false) => "Show finished tasks".into(),
            (None, true) => "Hide finished tasks".into(),
        };
        let task_header = div()
            .flex()
            .items_center()
            .gap(crate::theme::px(6.))
            .child(
                widgets::clickable_active("finished", self.folding.finished)
                    .debug_selector(|| "finished".into())
                    .flex_none()
                    .size(crate::theme::px(22.))
                    .rounded(crate::theme::px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(self.folding.finished, |d| d.bg(theme::selected()))
                    .tooltip_show_delay(Duration::from_millis(160))
                    .tooltip(move |_, cx| cx.new(|_| HoverTip(tip.clone())).into())
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_finished(cx)))
                    .child(filter_icon(self.folding.finished)),
            )
            .child(head("Task"));
        div()
            .id("tasks")
            .size_full()
            .flex()
            .flex_col()
            .child(
                columns(task_header, head("Workers"), head("Status"))
                    .flex_none()
                    .py(crate::theme::px(8.)),
            )
            .child(div().flex_1().min_h_0().child(tree))
            .into_any_element()
    }
}
