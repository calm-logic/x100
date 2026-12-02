//! The Tasks tab: the task tree as a living roadmap, as a table, a timeline or a chart. It opens on
//! what is being worked on now and what is planned next, as a status filter on the Status column.
//! A row above the view stays put while the list scrolls: search on the left, over titles,
//! descriptions and comments, and the form factor on the right. In Table form each column header
//! opens the filters of its fields, and a set filter shows on its header as a pill that clears it.
//! In Timeline and Chart forms a filter icon lists every field, and the set ones show as pills.
//! Any branch collapses and opens, and a collapsed one says what under it needs the builder.
//! Clicking a task opens its detail view across the full panel.
//!
//! The rows are worked out by `x100_client::roadmap` under the shared task filter. Each is a
//! cached view of its own, so one task changing redraws that row alone, and the list lays out only
//! the rows in view.

mod chart;
mod timeline_view;

use std::collections::HashMap;
use std::time::Duration;

use gpui::{
    AnyElement, App, Bounds, BoxShadow, Context, Div, ElementId, Entity, EventEmitter, Focusable,
    FontWeight, KeyDownEvent, PathBuilder, Pixels, Rgba, ScrollHandle, SharedString, Stateful,
    StyleRefinement, Subscription, UniformListScrollHandle, Window, canvas, div, point, prelude::*,
    px, uniform_list,
};
use x100_client::Change;
use x100_client::roadmap::{Folding, Roadmap, Row, Status};
use x100_client::task_view::{self, Column, Field, Form, Value};
use x100_client::timeline::{self, Timeline};
use x100_core::comment::Target;
use x100_core::fold::{ProjectPart, ProjectState, Record};
use x100_core::id::{AgentId, ProjectId, TaskId};
use x100_core::spec::SpecKind;
use x100_core::task::Phase;
use x100_core::task_history::{Range, Series};
use x100_core::task_search::{TaskFilter, TaskStatus};
use x100_core::time::Timestamp;
use x100_proto::TaskTimesList;

use crate::chat::icons::drawn;
use crate::input::{InputEvent, TextInput};
use crate::review::{ReviewEvent, ReviewView};
use crate::session::{Session, SessionEvent};
use crate::thread::{ThreadEvent, ThreadView};
use crate::{face, notice, select, theme, widgets};

pub const ROW_HEIGHT: f32 = 52.;
/// How far each level of the tree is set in.
const INDENT: f32 = 18.;
const WORKERS_W: f32 = 140.;
const STATUS_W: f32 = 130.;

pub(crate) fn status_colour(status: Status) -> Rgba {
    match status {
        Status::NewIdea | Status::Queued | Status::Assigned | Status::Discarded => theme::muted(),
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
            .px(px(9.))
            .py(px(5.))
            .rounded(px(7.))
            .bg(theme::raised())
            .shadow(vec![BoxShadow {
                color: gpui::hsla(0., 0., 0., 0.55),
                offset: point(px(0.), px(4.)),
                blur_radius: px(14.),
                spread_radius: px(0.),
                inset: false,
            }])
            .text_size(px(theme::TINY))
            .text_color(theme::body())
            .child(self.0.clone())
    }
}

/// The funnel: a filter, bright once one is set.
fn filter_icon(active: bool) -> impl IntoElement {
    let colour = if active { theme::text() } else { theme::dim() };
    div().flex_none().size(px(13.)).child(
        canvas(
            |_, _, _| (),
            move |bounds: Bounds<Pixels>, (), window, _| {
                let s = f32::from(bounds.size.width.min(bounds.size.height));
                let o = bounds.origin;
                let pts = [
                    point(o.x + px(s * 0.12), o.y + px(s * 0.18)),
                    point(o.x + px(s * 0.88), o.y + px(s * 0.18)),
                    point(o.x + px(s * 0.58), o.y + px(s * 0.54)),
                    point(o.x + px(s * 0.58), o.y + px(s * 0.86)),
                    point(o.x + px(s * 0.42), o.y + px(s * 0.78)),
                    point(o.x + px(s * 0.42), o.y + px(s * 0.54)),
                ];
                let mut builder = PathBuilder::stroke(px(1.2));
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
        .gap(px(12.))
        .px(px(16.))
        .child(div().flex_1().min_w_0().child(task))
        .child(div().flex_none().w(px(WORKERS_W)).child(workers))
        .child(div().flex_none().w(px(STATUS_W)).child(status))
}

impl Render for TaskRow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        let Some(m) = self.model.clone() else {
            return div().into_any_element();
        };
        let (id, number) = (m.id, m.number);
        // Finished, or shown only for the tasks under it that the filter passes.
        let finished = m.branch == Phase::Done || m.context;
        let chevron = match m.below {
            Some(_) => widgets::clickable(("task-fold", number))
                .flex_none()
                .w(px(14.))
                .text_size(px(theme::TEXT))
                .debug_selector(move || format!("task-fold-{number}"))
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(RowEvent::Toggle(id));
                }))
                .child(if m.collapsed { "\u{25b8}" } else { "\u{25be}" })
                .into_any_element(),
            None => div().flex_none().w(px(14.)).into_any_element(),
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
                                    .child(select::label(m.title.clone())),
                            )
                            .children(m.needs_words().map(|w| {
                                div()
                                    .flex_none()
                                    .debug_selector(move || format!("task-needs-{number}"))
                                    .px(px(7.))
                                    .rounded_full()
                                    .bg(theme::raised())
                                    .text_size(px(theme::TINY))
                                    .text_color(theme::ask())
                                    .child(select::label(w))
                            })),
                    )
                    .child(
                        div()
                            .text_size(px(theme::TINY))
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
            .gap(px(5.))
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
                        .text_size(px(theme::TINY))
                        .text_color(theme::muted())
                        .child(format!("+{overflow}")),
                )
            });
        let status = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(theme::SMALL))
            .text_color(status_colour(m.status))
            .child(widgets::dot(7., status_colour(m.status)))
            .child(select::label(m.status.label()));
        columns(task, workers, status)
            .id(("task", number))
            .debug_selector(move || format!("task-row-{number}"))
            .h(px(ROW_HEIGHT))
            .cursor_pointer()
            .when(self.open, |d| d.bg(theme::selected()))
            .hover(|s| s.bg(theme::hover()))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(RowEvent::Open(id))))
            .into_any_element()
    }
}

/// A popover of the Tasks view: one open at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Menu {
    /// A column header's filters, in Table form.
    Column(Column),
    /// The list of every field, from the filter icon in Timeline and Chart.
    Fields,
    /// One field's filter, chosen from that list or from its pill.
    Field(Field),
    /// The form factor: Table, Timeline or Chart.
    Form,
}

pub struct TasksView {
    session: Entity<Session>,
    project: ProjectId,
    folding: Folding,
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
    form: Form,
    menu: Option<Menu>,
    search: Entity<TextInput>,
    /// The search field is open.
    searching: bool,
    range: Range,
    /// The chart's series, once the daemon has answered.
    series: Option<Result<Series, String>>,
    /// Each task's times and the daemon's time, once it has answered.
    times: Option<TaskTimesList>,
    /// A request for the chart or the timeline is out; `again` asks for another when it is back,
    /// because what it answers changed meanwhile.
    asking: bool,
    again: bool,
    timeline: Option<Timeline>,
    folded_lanes: Vec<Option<AgentId>>,
    timeline_scroll: ScrollHandle,
    _search: Subscription,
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
        let search =
            cx.new(|cx| TextInput::new("Search titles, descriptions, comments", false, cx));
        let search_sub = cx.subscribe(&search, |this, input, event, cx| {
            if *event == InputEvent::Changed {
                let text = input.read(cx).text().trim().to_owned();
                this.folding.filter.query = (!text.is_empty()).then_some(text);
                this.filtered(cx);
            }
        });
        let mut view = Self {
            session,
            project,
            folding: Folding::default(),
            rows: HashMap::new(),
            listed: Vec::new(),
            thread: None,
            review: None,
            scroll: UniformListScrollHandle::new(),
            laid: 0,
            stale: false,
            form: Form::Table,
            menu: None,
            search,
            searching: false,
            range: Range::Week,
            series: None,
            times: None,
            asking: false,
            again: false,
            timeline: None,
            folded_lanes: Vec::new(),
            timeline_scroll: ScrollHandle::new(),
            _search: search_sub,
            _subscription: subscription,
        };
        view.refresh(cx);
        view
    }

    /// The rows shown, in order.
    pub fn rows(&self) -> Vec<Entity<TaskRow>> {
        self.listed.iter().map(|t| self.rows[t].0.clone()).collect()
    }

    pub fn filter(&self) -> &TaskFilter {
        &self.folding.filter
    }

    pub fn form(&self) -> Form {
        self.form
    }

    pub fn menu(&self) -> Option<Menu> {
        self.menu
    }

    pub fn range(&self) -> Range {
        self.range
    }

    pub fn series(&self) -> Option<&Result<Series, String>> {
        self.series.as_ref()
    }

    pub fn timeline(&self) -> Option<&Timeline> {
        self.timeline.as_ref()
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

    /// Shows every status, or only the work not yet finished.
    pub fn toggle_finished(&mut self, cx: &mut Context<Self>) {
        self.folding.toggle_finished();
        self.filtered(cx);
    }

    pub fn toggle(&mut self, task: TaskId, cx: &mut Context<Self>) {
        self.folding.toggle(task);
        self.refresh(cx);
    }

    /// Opens a popover, or closes it when it is the one open.
    pub fn open_menu(&mut self, menu: Menu, cx: &mut Context<Self>) {
        self.menu = (self.menu != Some(menu)).then_some(menu);
        cx.notify();
    }

    pub fn close_menu(&mut self, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            cx.notify();
        }
    }

    /// Switches the form factor, keeping the filter.
    pub fn set_form(&mut self, form: Form, cx: &mut Context<Self>) {
        self.menu = None;
        if self.form != form {
            self.form = form;
            self.refresh(cx);
            self.ask_daemon(cx);
        }
        cx.notify();
    }

    pub fn set_range(&mut self, range: Range, cx: &mut Context<Self>) {
        if self.range != range {
            self.range = range;
            self.ask_daemon(cx);
            cx.notify();
        }
    }

    /// Turns a value of a field's filter on or off.
    pub fn choose(&mut self, value: &Value, cx: &mut Context<Self>) {
        let now = self.now();
        task_view::toggle(&mut self.folding.filter, value, now);
        self.filtered(cx);
    }

    pub fn clear_field(&mut self, field: Field, cx: &mut Context<Self>) {
        field.clear(&mut self.folding.filter);
        self.filtered(cx);
    }

    pub fn clear_column(&mut self, column: Column, cx: &mut Context<Self>) {
        column.clear(&mut self.folding.filter);
        self.filtered(cx);
    }

    /// Opens the search field and gives it the keyboard.
    pub fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.searching = true;
        window.focus(&self.search.focus_handle(cx), cx);
        cx.notify();
    }

    /// Empties and closes the search field.
    pub fn close_search(&mut self, cx: &mut Context<Self>) {
        self.searching = false;
        self.search.update(cx, |s, cx| s.set_text("", cx));
        if self.folding.filter.query.take().is_some() {
            self.filtered(cx);
        }
        cx.notify();
    }

    pub fn fold_lane(&mut self, lane: Option<AgentId>, cx: &mut Context<Self>) {
        match self.folded_lanes.iter().position(|l| *l == lane) {
            Some(i) => {
                self.folded_lanes.remove(i);
            }
            None => self.folded_lanes.push(lane),
        }
        self.refresh(cx);
        cx.notify();
    }

    /// The daemon's time as it last said, or the machine's before it has: what a relative filter
    /// and the timeline measure from.
    fn now(&self) -> Timestamp {
        if let Some(t) = &self.times {
            return t.now;
        }
        if let Some(Ok(series)) = &self.series
            && let Some(last) = series.buckets.last()
        {
            return last.end;
        }
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        Timestamp::from_millis(ms)
    }

    /// The filter changed: the rows follow, and the chart asks again.
    fn filtered(&mut self, cx: &mut Context<Self>) {
        self.refresh(cx);
        if self.form == Form::Chart {
            self.ask_daemon(cx);
        }
        cx.notify();
    }

    /// Asks the daemon for what the chart or the timeline draws, one request at a time.
    fn ask_daemon(&mut self, cx: &mut Context<Self>) {
        if self.form == Form::Table {
            return;
        }
        if self.asking {
            self.again = true;
            return;
        }
        self.asking = true;
        let client = self.session.read(cx).client().clone();
        let project = self.project;
        match self.form {
            Form::Chart => {
                let (range, filter) = (self.range, self.folding.filter.clone());
                notice::run(
                    cx,
                    async move { client.task_series(project, range, filter).await },
                    |this, result, cx| {
                        this.series = Some(result.map_err(|e| notice_words(&e)));
                        this.answered(cx);
                    },
                );
            }
            Form::Timeline => notice::run(
                cx,
                async move { client.task_times(project).await },
                |this, result, cx| {
                    if let Ok(times) = result {
                        this.times = Some(times);
                    }
                    this.answered(cx);
                },
            ),
            Form::Table => {}
        }
    }

    fn answered(&mut self, cx: &mut Context<Self>) {
        self.asking = false;
        if std::mem::take(&mut self.again) {
            self.ask_daemon(cx);
        }
        self.refresh(cx);
        cx.notify();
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
        if self.form == Form::Timeline {
            let now = self.now();
            let times = self.times.as_ref().map_or(&[][..], |t| t.tasks.as_slice());
            let folded = self.folded_lanes.clone();
            self.timeline = self.session.read(cx).project(self.project, |p, _| {
                timeline::lay_out(p, &folding.filter, times, now, &folded)
            });
        }
        let open = match self.thread().map(|t| t.read(cx).on()) {
            Some(Target::Task(t)) => Some(t),
            _ => None,
        };
        let ids: Vec<TaskId> = map.rows.iter().map(|r| r.id).collect();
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
        if ids != self.listed {
            self.listed = ids;
            cx.notify();
        }
    }

    /// Reads the project, for the controls that list what it holds.
    fn with_project<T: Default>(&self, cx: &App, f: impl FnOnce(&ProjectState) -> T) -> T {
        self.session
            .read(cx)
            .project(self.project, |p, _| f(p))
            .unwrap_or_default()
    }
}

/// What a failed request says, beside the chart.
fn notice_words(outcome: &notice::Outcome) -> String {
    match outcome {
        notice::Outcome::Working => String::new(),
        notice::Outcome::Unavailable(t) | notice::Outcome::Failed(t) => t.clone(),
    }
}

/// A status's own colour, the same in the popover, the timeline and the chart.
pub(crate) fn status_hue(status: TaskStatus) -> Rgba {
    match status {
        TaskStatus::NewIdea => theme::dim(),
        TaskStatus::Queued => gpui::rgb(0x7d8fa8),
        TaskStatus::Assigned => gpui::rgb(0x9a8a5a),
        TaskStatus::InProgress => theme::ask(),
        TaskStatus::InReview => gpui::rgb(0xb79df5),
        TaskStatus::Promoting => theme::link(),
        TaskStatus::Done => theme::live(),
        TaskStatus::Discarded => gpui::rgb(0x45454b),
    }
}

/// A small icon button that holds one drawn icon.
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

/// The floating panel a popover is drawn in, anchored under what opened it, closing on a click
/// outside.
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

/// A filter's pill: the funnel and an x that clears it. `words` says what it holds, in Timeline
/// and Chart where no column header carries it.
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
    /// The row that stays above the list: search on the left, the filters in Timeline and Chart,
    /// and the form factor on the right.
    fn bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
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

    /// Every field, each with what it holds: the list the filter icon opens.
    fn fields_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let now = self.now();
        let summaries: Vec<(Field, Option<String>)> = self.with_project(cx, |p| {
            Field::EVERY
                .into_iter()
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

    /// One field's filter: its name, a clear button once set, and its choices. `back` adds the
    /// way back to the list of fields.
    fn field_menu(&self, field: Field, back: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let now = self.now();
        let filter = &self.folding.filter;
        let choices = self.with_project(cx, |p| field.choices(p, filter, now));
        // A role's face beside it: its first agent's.
        let looks: Vec<(String, x100_core::appearance::Appearance)> = if field == Field::Assignee {
            self.with_project(cx, |p| {
                p.agents().map(|a| (a.role.clone(), a.appearance)).collect()
            })
        } else {
            Vec::new()
        };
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
                        Value::Assignee(role) => looks
                            .iter()
                            .find(|(r, _)| r == role)
                            .map(|(_, look)| face::face(16., *look).into_any_element()),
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

    /// A column's header cell: its name, opening its filters, and its pill once one is set.
    fn header(&self, column: Column, cx: &mut Context<Self>) -> AnyElement {
        let open = self.menu == Some(Menu::Column(column));
        let set = column.is_set(&self.folding.filter);
        let name = column.label();
        let key: &'static str = match column {
            Column::Task => "task",
            Column::Workers => "workers",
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
                let body = div().flex().flex_col().gap(px(12.)).children(
                    column
                        .fields()
                        .iter()
                        .map(|f| self.field_menu(*f, false, cx).into_any_element())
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

    fn table(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let count = self.listed.len();
        let tree = if count == 0 {
            div()
                .p(px(24.))
                .text_size(px(theme::TEXT))
                .text_color(theme::dim())
                .child(if self.folding.filter.is_empty() {
                    "No tasks yet. The chief plans them once it has a brief."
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
                    self.header(Column::Workers, cx),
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

/// A field's heading inside a popover.
fn heading(text: &'static str) -> Div {
    div()
        .px(px(4.))
        .text_size(px(theme::TINY))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::dim())
        .child(text.to_uppercase())
}

/// A choice's mark: a box that takes a tick, or a round one for a field that takes one value.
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

impl Render for TasksView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.stale) {
            self.refresh(cx);
            self.ask_daemon(cx);
        }
        if let Some(review) = self.review() {
            return div().size_full().child(review.clone()).into_any_element();
        }
        if let Some(thread) = self.thread() {
            return div().size_full().child(thread.clone()).into_any_element();
        }
        let body = match self.form {
            Form::Table => self.table(cx),
            Form::Timeline => timeline_view::render(self, cx),
            Form::Chart => chart::render(self, cx),
        };
        div()
            .id("tasks")
            .size_full()
            .flex()
            .flex_col()
            .child(self.bar(cx))
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }
}
