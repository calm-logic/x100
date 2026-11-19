//! The Tasks tab: the task tree as a living roadmap. It opens on what is being worked on now and
//! what is planned next; finished work is folded away behind one control that says how much
//! there is, and shows in place in the tree when opened. Any branch collapses and opens, and a
//! collapsed one keeps its roll-up and says what under it needs the builder. A click on a task
//! opens its thread beside the tree.
//!
//! The rows are worked out by `x100_client::roadmap`. Each is a cached view of its own, so one
//! task changing redraws that row alone, and the list lays out only the rows in view.

use std::collections::HashMap;

use gpui::{
    Context, Entity, EventEmitter, FontWeight, Rgba, StyleRefinement, Subscription,
    UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use x100_client::Change;
use x100_client::roadmap::{Folding, Roadmap, Row, Status};
use x100_core::comment::Target;
use x100_core::control::StopTarget;
use x100_core::fold::{ProjectPart, Record};
use x100_core::id::{ProjectId, TaskId};
use x100_core::task::Phase;

use crate::review::{ReviewEvent, ReviewView};
use crate::session::{Session, SessionEvent};
use crate::thread::{ThreadEvent, ThreadView};
use crate::{theme, widgets};

pub const ROW_HEIGHT: f32 = 52.;
/// How far each level of the tree is set in.
const INDENT: f32 = 18.;
const BELOW_W: f32 = 200.;
const STATUS_W: f32 = 130.;

fn colour(status: Status) -> Rgba {
    match status {
        Status::NewIdea => theme::muted(),
        Status::InProgress => theme::ask(),
        Status::Stopped => theme::ask(),
        Status::InReview { failed: false } => gpui::rgb(0xb79df5),
        Status::InReview { failed: true } | Status::Failed => theme::error(),
        Status::Promoting => theme::link(),
        Status::Done => theme::live(),
    }
}

/// What a row asks of the tab.
pub enum RowEvent {
    /// Collapse its branch, or open it.
    Toggle(TaskId),
    /// Open its thread.
    Open(TaskId),
}

/// One task. Redraws only when what it shows has changed.
pub struct TaskRow {
    session: Entity<Session>,
    project: ProjectId,
    id: TaskId,
    renders: usize,
    model: Option<Row>,
    /// Its thread is open.
    open: bool,
    /// A thread is open beside the tree, so what is under it goes in its second line.
    narrow: bool,
    stopping: Option<crate::notice::Outcome>,
}

impl EventEmitter<RowEvent> for TaskRow {}

impl TaskRow {
    fn set(&mut self, row: Row, open: bool, narrow: bool, cx: &mut Context<Self>) {
        if self.model.as_ref() != Some(&row) || (self.open, self.narrow) != (open, narrow) {
            self.model = Some(row);
            (self.open, self.narrow) = (open, narrow);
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

    /// Stops the task with its branch, or starts it again.
    pub fn stop_or_start(&mut self, cx: &mut Context<Self>) {
        self.stopping = Some(crate::notice::Outcome::Working);
        cx.notify();
        crate::needs::stop_or_start(
            &self.session.clone(),
            self.project,
            StopTarget::Task(self.id),
            cx,
            |this, result, cx| {
                this.stopping = result.err();
                cx.notify();
            },
        );
    }
}

/// The task, what is under it unless a thread beside the tree leaves no room, and its status.
fn columns(
    task: impl IntoElement,
    below: Option<impl IntoElement>,
    status: impl IntoElement,
) -> gpui::Div {
    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(12.))
        .px(px(16.))
        .child(div().flex_1().min_w_0().child(task))
        .children(below.map(|b| div().flex_none().w(px(BELOW_W)).child(b)))
        .child(div().flex_none().w(px(STATUS_W)).child(status))
}

impl Render for TaskRow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        let Some(m) = self.model.clone() else {
            return div().into_any_element();
        };
        let (id, number) = (m.id, m.number);
        let finished = m.branch == Phase::Done;
        let chevron = div()
            .flex_none()
            .w(px(14.))
            .text_size(px(theme::TEXT))
            .text_color(theme::muted());
        let chevron = match m.below {
            Some(_) => chevron
                .id(("task-fold", number))
                .debug_selector(move || format!("task-fold-{number}"))
                .cursor_pointer()
                .hover(|s| s.text_color(theme::text()))
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(RowEvent::Toggle(id));
                }))
                .child(if m.collapsed { "\u{25b8}" } else { "\u{25be}" })
                .into_any_element(),
            None => chevron.into_any_element(),
        };
        let mut about = vec![m.code(), m.level.label().to_owned()];
        if let (true, Some(b)) = (self.narrow, m.below) {
            about.push(b.words());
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
            .child(div().flex_none().w(px(INDENT * m.depth as f32)))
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
                            .gap(px(7.))
                            .text_size(px(theme::TEXT))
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
                                    .child(m.title.clone()),
                            )
                            .children(m.needs_words().map(|w| {
                                div()
                                    .flex_none()
                                    .debug_selector(move || format!("task-needs-{number}"))
                                    .px(px(7.))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(theme::ask())
                                    .text_size(px(theme::TINY))
                                    .text_color(theme::ask())
                                    .child(w)
                            }))
                            .when(m.stoppable, |d| {
                                d.child(
                                    widgets::button(
                                        ("stop-task", number),
                                        crate::needs::stop_label(m.status == Status::Stopped),
                                    )
                                    .debug_selector(move || format!("stop-task-{number}"))
                                    .py(px(2.))
                                    .text_size(px(theme::TINY))
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.stop_or_start(cx)
                                        },
                                    )),
                                )
                            })
                            .children(self.stopping.as_ref().map(crate::notice::line)),
                    )
                    .child(
                        div()
                            .text_size(px(theme::TINY))
                            .text_color(theme::dim())
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .debug_selector(move || format!("task-signals-{number}"))
                            .child(about.join(" \u{b7} ")),
                    ),
            );
        let below = (!self.narrow).then(|| {
            div()
                .text_size(px(theme::TINY))
                .text_color(theme::muted())
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .children(m.below.map(|b| b.words()))
        });
        let status = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(theme::SMALL))
            .text_color(colour(m.status))
            .child(widgets::dot(7., colour(m.status)))
            .child(m.status.label());
        columns(task, below, status)
            .id(("task", number))
            .debug_selector(move || format!("task-row-{number}"))
            .h(px(ROW_HEIGHT))
            .border_b_1()
            .border_color(theme::line())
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

impl TasksView {
    pub fn new(session: Entity<Session>, project: ProjectId, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| {
            let ours = match event {
                SessionEvent::Changed(Change::Project { project, changes }) => {
                    *project == this.project
                        && (changes.parts.contains(&ProjectPart::Tasks)
                            || changes.parts.contains(&ProjectPart::Team)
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
        let sub = cx.subscribe(&view, |this, _, ReviewEvent::Close, cx| {
            this.review = None;
            cx.notify();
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

    /// Opens a task's thread beside the tree, or closes it when it is the one open.
    pub fn open(&mut self, task: TaskId, cx: &mut Context<Self>) {
        self.open_target(Target::Task(task), cx);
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
                ThreadEvent::Open(on) => this.open_target(*on, cx),
                ThreadEvent::Review(task) => this.open_review(*task, cx),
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
        let narrow = self.thread.is_some();
        let open = match self.thread().map(|t| t.read(cx).on()) {
            Some(Target::Task(t)) => Some(t),
            _ => None,
        };
        let ids: Vec<TaskId> = map.rows.iter().map(|r| r.id).collect();
        let finished = map.finished_words();
        for row in map.rows {
            let id = row.id;
            if !self.rows.contains_key(&id) {
                let (session, project) = (self.session.clone(), self.project);
                let entity = cx.new(|_| TaskRow {
                    session,
                    project,
                    id,
                    renders: 0,
                    model: None,
                    open: false,
                    narrow: false,
                    stopping: None,
                });
                let sub = cx.subscribe(&entity, |this, _, event, cx| match event {
                    RowEvent::Toggle(t) => this.toggle(*t, cx),
                    RowEvent::Open(t) => this.open(*t, cx),
                });
                self.rows.insert(id, (entity, sub));
            }
            self.rows[&id]
                .0
                .update(cx, |r, cx| r.set(row, open == Some(id), narrow, cx));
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
        let head = |t: &'static str| {
            div()
                .text_size(px(theme::TINY))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::dim())
                .child(t.to_uppercase())
        };
        let count = self.listed.len();
        let tree = if count == 0 {
            div()
                .p(px(24.))
                .text_size(px(theme::TEXT))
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
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(16.))
                    .py(px(8.))
                    .text_size(px(theme::SMALL))
                    .text_color(theme::muted())
                    .child(
                        div()
                            .flex_1()
                            .child("In progress and planned, as the tree of work"),
                    )
                    .children(self.finished.clone().map(|words| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .debug_selector(|| "finished-count".into())
                                    .child(words),
                            )
                            .child(
                                widgets::button(
                                    "finished",
                                    if self.folding.finished {
                                        "Fold away"
                                    } else {
                                        "Show"
                                    },
                                )
                                .debug_selector(|| "finished".into())
                                .py(px(3.))
                                .text_size(px(theme::TINY))
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_finished(cx))),
                            )
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .border_t_1()
                    .border_color(theme::line())
                    .child(
                        div()
                            .id("tasks")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .child(
                                columns(
                                    head("Task"),
                                    self.thread.is_none().then(|| head("Under it")),
                                    head("Status"),
                                )
                                .flex_none()
                                .py(px(8.))
                                .border_b_1()
                                .border_color(theme::line()),
                            )
                            .child(div().flex_1().min_h_0().child(tree)),
                    )
                    .children(self.thread().map(|t| {
                        div()
                            .flex_none()
                            .w(gpui::relative(0.44))
                            .min_w(px(360.))
                            .h_full()
                            .child(t.clone())
                    })),
            )
            .into_any_element()
    }
}
