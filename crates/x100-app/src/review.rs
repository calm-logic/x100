use std::collections::BTreeSet;

use crate::zoom::px;
use gpui::{
    Context, Entity, EventEmitter, FontWeight, ListAlignment, ListState, SharedString,
    Subscription, Window, div, list, prelude::*,
};
use x100_client::Change;
use x100_client::file_links::FileLink;
use x100_client::review::{Review, Row, rows, summary, wrap};
use x100_core::action::{Decision, Request};
use x100_core::comment::LineRef;
use x100_core::fold::{MergeStage, ProjectPart, ProjectState, Record};
use x100_core::git::CommitId;
use x100_core::id::{ActionId, ProjectId, TaskId};
use x100_core::review::{FileStatus, LineKind, MergeDiff, MergeKey};
use x100_proto::FileFrom;

use crate::chat::icons::drawn;
use crate::found::FileTarget;
use crate::input::{InputEvent, TextInput};
use crate::notice::{self, Outcome};
use crate::select;
use crate::session::{Session, SessionEvent};
use crate::tabs::Open;
use crate::{glass, theme, widgets};

#[derive(Clone, PartialEq, Eq)]
struct Candidate {
    key: MergeKey,
    commit: CommitId,
}

impl Candidate {
    fn read(p: &ProjectState, task: TaskId) -> Option<Self> {
        let merge = p.task_merge(task)?;
        Some(Self {
            key: merge.key,
            commit: merge.candidate?.clone(),
        })
    }
}

pub struct ReviewView {
    session: Entity<Session>,
    project: ProjectId,
    task: TaskId,
    model: Option<Review>,
    candidate: Option<Candidate>,
    diff: Option<Result<MergeDiff, String>>,
    diff_request: u64,
    page: usize,
    rows: Vec<Row>,
    parsed: std::collections::HashMap<usize, crate::markdown::Markdown>,
    list: ListState,
    line: Option<LineRef>,
    columns: usize,
    whole: BTreeSet<(String, u32, bool)>,
    comment: Entity<TextInput>,
    note: Entity<TextInput>,
    outcome: Option<Outcome>,
    action_request: u64,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Open> for ReviewView {}

impl ReviewView {
    pub fn new(
        session: Entity<Session>,
        project: ProjectId,
        task: TaskId,
        cx: &mut Context<Self>,
    ) -> Self {
        let comment = cx.new(|cx| TextInput::new("Comment on this line", true, cx));
        let note = cx.new(|cx| TextInput::new("What to change, for Send back", true, cx));
        let subscriptions = vec![
            cx.subscribe(&session, |this, _, event, cx| match event {
                SessionEvent::Changed(Change::Project { project, changes })
                    if *project == this.project
                        && (changes
                            .records
                            .iter()
                            .any(|r| matches!(r, Record::Task(t) if *t == this.task))
                            || changes.parts.contains(&ProjectPart::HeldActions)
                            || changes.parts.contains(&ProjectPart::Files)
                            || changes.parts.contains(&ProjectPart::Team)) =>
                {
                    this.refresh(cx)
                }
                SessionEvent::Changed(Change::Reset) => this.refresh(cx),
                SessionEvent::FilesMoved(moved) if moved.reaches(this.project) => {
                    this.parsed.clear();
                    cx.notify();
                }
                _ => {}
            }),
            cx.subscribe(&comment, |this, _, event, cx| {
                if *event == InputEvent::Submit {
                    this.post(cx);
                }
            }),
        ];
        let mut view = Self {
            session,
            project,
            task,
            model: None,
            candidate: None,
            diff: None,
            diff_request: 0,
            page: 0,
            rows: Vec::new(),
            parsed: Default::default(),
            list: ListState::new(0, ListAlignment::Top, px(600.)),
            line: None,
            columns: COLUMNS_BEFORE_LAYOUT,
            whole: BTreeSet::new(),
            comment,
            note,
            outcome: None,
            action_request: 0,
            _subscriptions: subscriptions,
        };
        view.refresh(cx);
        view
    }

    pub fn task(&self) -> TaskId {
        self.task
    }

    pub fn shown(&self) -> Option<&Review> {
        self.model.as_ref()
    }

    pub fn diff(&self) -> Option<&Result<MergeDiff, String>> {
        self.diff.as_ref()
    }

    pub fn is_working(&self) -> bool {
        self.outcome == Some(Outcome::Working)
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn picked(&self) -> Option<(String, u32, bool)> {
        let line = self.line.as_ref()?;
        Some((line.file.clone(), line.line, line.removed))
    }

    pub fn drawn(&self, text: &str, key: &(String, u32, bool)) -> (Vec<String>, usize) {
        wrap(text, self.columns, self.whole.contains(key))
    }

    pub fn show_all(&mut self, key: (String, u32, bool), cx: &mut Context<Self>) {
        self.whole.insert(key);
        self.list.remeasure();
        cx.notify();
    }

    fn columns(&self, window: &Window) -> Option<usize> {
        let width = self.list.viewport_bounds().size.width;
        if width <= px(0.) {
            return None;
        }
        let ts = window.text_system();
        let font = ts.resolve_font(&gpui::font(theme::MONO));
        let advance = ts.advance(font, px(theme::SMALL), 'm').ok()?.width;
        (advance > px(0.)).then(|| ((width - px(LINE_INSET)) / advance).floor().max(8.) as usize)
    }

    fn live_candidate(&self, cx: &gpui::App) -> Option<Candidate> {
        self.session
            .read(cx)
            .project(self.project, |p, _| Candidate::read(p, self.task))
            .flatten()
    }

    fn ready(&self) -> Option<&Candidate> {
        let candidate = self.candidate.as_ref()?;
        let Some(Ok(diff)) = &self.diff else {
            return None;
        };
        (diff.commit == candidate.commit).then_some(candidate)
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let task = self.task;
        let (model, candidate) = self
            .session
            .read(cx)
            .project(self.project, |p, _| {
                (Review::read(p, task), Candidate::read(p, task))
            })
            .unwrap_or_default();
        self.model = model;
        if self.candidate == candidate {
            self.lay_out(cx);
            cx.notify();
            return;
        }
        self.candidate = candidate;
        self.line = None;
        self.comment.update(cx, |i, cx| i.set_text("", cx));
        self.note.update(cx, |i, cx| i.set_text("", cx));
        self.whole.clear();
        self.action_request += 1;
        self.outcome = None;
        self.load(0, cx);
    }

    pub fn load(&mut self, page: usize, cx: &mut Context<Self>) {
        self.page = page;
        self.diff = None;
        self.lay_out(cx);
        self.diff_request += 1;
        cx.notify();
        let Some(expected) = self.candidate.clone() else {
            return;
        };
        let request = self.diff_request;
        let client = self.session.read(cx).client().clone();
        let (project, task) = (self.project, self.task);
        notice::run(
            cx,
            async move { client.merge_diff(project, task, page).await },
            move |this, result, cx| {
                if this.diff_request != request
                    || this.live_candidate(cx).as_ref() != Some(&expected)
                {
                    return;
                }
                this.diff = Some(match result {
                    Ok(diff)
                        if diff.task == task
                            && diff.commit == expected.commit
                            && diff.page == page =>
                    {
                        Ok(diff)
                    }
                    Ok(_) => Err("The diff no longer matches this review.".into()),
                    Err(Outcome::Failed(why) | Outcome::Unavailable(why)) => Err(why),
                    Err(Outcome::Working) => unreachable!(),
                });
                this.lay_out(cx);
                cx.notify();
            },
        );
    }

    fn lay_out(&mut self, cx: &mut Context<Self>) {
        let rows = match &self.diff {
            Some(Ok(diff)) => self
                .session
                .read(cx)
                .project(self.project, |p, _| rows(p, diff))
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        if rows != self.rows {
            self.list.reset(rows.len());
            self.rows = rows;
            self.parsed.clear();
        }
    }

    fn line_is_current(&self, at: &LineRef, cx: &gpui::App) -> bool {
        self.ready().is_some_and(|candidate| {
            candidate.commit == at.commit && self.live_candidate(cx).as_ref() == Some(candidate)
        })
    }

    fn pick(&mut self, at: LineRef, window: &mut Window, cx: &mut Context<Self>) {
        if !self.line_is_current(&at, cx) {
            return;
        }
        if self.line.as_ref() != Some(&at) {
            self.line = Some(at);
            self.comment.update(cx, |i, cx| i.set_text("", cx));
        }
        window.focus(
            &gpui::Focusable::focus_handle(self.comment.read(cx), cx),
            cx,
        );
        cx.notify();
    }

    pub fn post(&mut self, cx: &mut Context<Self>) {
        if self.is_working() {
            return;
        }
        let comment = self.comment.read(cx);
        let body = comment.text().trim().to_owned();
        let revision = comment.revision();
        let Some(at) = self.line.clone() else {
            return;
        };
        if comment.is_composing() || body.is_empty() || !self.line_is_current(&at, cx) {
            return;
        }
        let client = self.session.read(cx).client().clone();
        let (project, task) = (self.project, self.task);
        self.run(
            async move {
                client
                    .comment_on_line(project, task, at, body)
                    .await
                    .map(drop)
            },
            move |this, cx| {
                if this.comment.read(cx).revision() == revision {
                    this.comment.update(cx, |i, cx| i.set_text("", cx));
                    this.line = None;
                }
            },
            cx,
        );
    }

    fn held_for(&self, candidate: &Candidate, cx: &gpui::App) -> Option<ActionId> {
        self.session
            .read(cx)
            .project(self.project, |p, _| {
                let merge = p.task_merge(self.task)?;
                let action = &merge.action?.action;
                (merge.stage() == MergeStage::Held
                    && merge.candidate == Some(&candidate.commit)
                    && merge.key == candidate.key
                    && matches!(action.request, Request::Merge { run, task }
                        if run == candidate.key.run && task == candidate.key.task))
                .then_some(action.id)
            })
            .flatten()
    }

    fn approve(&mut self, candidate: &Candidate, action: ActionId, cx: &mut Context<Self>) {
        if self.ready() != Some(candidate) || self.held_for(candidate, cx) != Some(action) {
            return;
        }
        let client = self.session.read(cx).client().clone();
        let project = self.project;
        self.run(
            async move {
                client
                    .decide_action(project, action, Decision::Approved)
                    .await
            },
            |_, _| {},
            cx,
        );
    }

    fn send_back(&mut self, candidate: &Candidate, cx: &mut Context<Self>) {
        let note = self.note.read(cx);
        if note.is_composing() || self.candidate.as_ref() != Some(candidate) {
            return;
        }
        let current = self.session.read(cx).project(self.project, |p, _| {
            p.task_merge(self.task).is_some_and(|merge| {
                merge.key == candidate.key
                    && merge.candidate == Some(&candidate.commit)
                    && matches!(merge.stage(), MergeStage::Held | MergeStage::CheckStuck)
            })
        });
        if current != Some(true) {
            return;
        }
        let revision = note.revision();
        let note = note.text().trim().to_owned();
        let client = self.session.read(cx).client().clone();
        let (project, task) = (self.project, self.task);
        self.run(
            async move { client.send_back(project, task, note).await },
            move |this, cx| {
                if this.note.read(cx).revision() == revision {
                    this.note.update(cx, |i, cx| i.set_text("", cx));
                }
            },
            cx,
        );
    }

    pub fn check_again(&mut self, cx: &mut Context<Self>) {
        let client = self.session.read(cx).client().clone();
        let (project, task) = (self.project, self.task);
        self.run(
            async move { client.check_again(project, task).await },
            |_, _| {},
            cx,
        );
    }

    fn run(
        &mut self,
        request: impl std::future::Future<Output = Result<(), x100_client::ClientError>> + 'static,
        after_success: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.is_working() {
            return;
        }
        self.action_request += 1;
        let action_request = self.action_request;
        self.outcome = Some(Outcome::Working);
        cx.notify();
        notice::run(cx, request, move |this, result, cx| {
            if this.action_request != action_request {
                return;
            }
            if result.is_ok() {
                after_success(this, cx);
            }
            this.outcome = result.err();
            cx.notify();
        });
    }

    fn comment_body(&mut self, i: usize, body: &str, cx: &mut Context<Self>) -> gpui::AnyElement {
        let id: SharedString = format!("review-comment-md-{i}").into();
        let (session, project) = (&self.session, self.project);
        self.parsed
            .entry(i)
            .or_insert_with(|| {
                crate::refs::parse(session, project, x100_proto::FileFrom::Main, body, cx)
            })
            .render_with_refs(&id, crate::tabs::opens_refs(cx))
    }

    fn file_from(&self, cx: &gpui::App) -> FileFrom {
        let Some(run) = self.candidate.as_ref().map(|candidate| candidate.key.run) else {
            return FileFrom::Main;
        };
        self.session
            .read(cx)
            .project(self.project, |p, _| {
                p.run(run).map(|r| FileFrom::Run {
                    agent: r.run.agent,
                    run,
                })
            })
            .flatten()
            .unwrap_or(FileFrom::Main)
    }

    fn current_file(&self, path: &str, cx: &gpui::App) -> Option<(FileTarget, SharedString)> {
        let Some(Ok(diff)) = &self.diff else {
            return None;
        };
        let file = diff.files.iter().find(|file| file.path == path)?;
        if file.status == FileStatus::Deleted {
            return None;
        }
        let session = self.session.read(cx);
        let link = FileLink {
            heading: None,
            path: path.to_owned(),
            line: None,
            col: None,
        };
        let crate::markdown::Ref::Path(id) =
            session.file_ref(self.project, self.file_from(cx), &link)?
        else {
            return None;
        };
        let target = session.file_target(id)?;
        let FileTarget::Repo { found, .. } = &target else {
            return None;
        };
        let tip = match found.from {
            FileFrom::Main => "Open the current file on main.".into(),
            FileFrom::Run { agent, .. } | FileFrom::Worktree { agent } => {
                let name = session.project(self.project, |p, _| p.name_of(agent))?;
                format!(
                    "Open the current file in {name}’s worktree for this review, with main as a fallback."
                )
            }
        };
        Some((target, tip.into()))
    }

    fn file_link(&self, path: String, cx: &Context<Self>) -> gpui::AnyElement {
        let Some((file, tip)) = self.current_file(&path, cx) else {
            return div()
                .debug_selector({
                    let id = format!("review-file-text-{path}");
                    move || id.clone()
                })
                .child(select::text(path))
                .into_any_element();
        };
        let id = format!("review-file-{path}");
        widgets::clickable(id.clone())
            .debug_selector(move || id.clone())
            .flex()
            .items_baseline()
            .gap(px(6.))
            .text_color(theme::link())
            .tooltip(move |_, cx| cx.new(|_| widgets::HoverTip(tip.clone())).into())
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Open::File(file.clone()))))
            .child(path)
            .child(
                div()
                    .text_size(px(theme::TINY))
                    .text_color(theme::muted())
                    .child("Open current file"),
            )
            .into_any_element()
    }

    fn link(
        &self,
        id: String,
        name: String,
        open: Option<Open>,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        match open {
            Some(open) => widgets::clickable(id.clone())
                .debug_selector(move || id.clone())
                .text_color(theme::link())
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(open.clone())))
                .child(name)
                .into_any_element(),
            None => div().child(select::text(name)).into_any_element(),
        }
    }

    fn row(&mut self, i: usize, cx: &mut Context<Self>) -> gpui::AnyElement {
        let text_of = |piece: String| {
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .child(select::label(piece))
        };
        let Some(row) = self.rows.get(i).cloned() else {
            return div().into_any_element();
        };
        let mono = || {
            div()
                .font_family(theme::MONO)
                .text_size(px(theme::SMALL))
                .whitespace_nowrap()
        };
        match row {
            Row::File {
                path,
                status,
                counts,
                note,
            } => div()
                .w_full()
                .pt(px(14.))
                .pb(px(6.))
                .px(px(14.))
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(
                    div()
                        .flex()
                        .gap(px(10.))
                        .items_baseline()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(theme::TEXT))
                                .text_color(theme::text())
                                .child(self.file_link(path, cx)),
                        )
                        .child(
                            div()
                                .text_size(px(theme::TINY))
                                .text_color(theme::muted())
                                .child(select::text(format!("{status} \u{b7} {counts}"))),
                        ),
                )
                .children(note.map(|n| {
                    div()
                        .text_size(px(theme::TINY))
                        .text_color(theme::dim())
                        .child(select::text(n))
                }))
                .into_any_element(),
            Row::Hunk { header } => mono()
                .px(px(14.))
                .py(px(2.))
                .text_color(theme::dim())
                .bg(gpui::rgb(0x141418))
                .child(select::text(header))
                .into_any_element(),
            Row::Line {
                path,
                kind,
                old,
                new,
                text,
            } => {
                let removed = kind == LineKind::Removed;
                let at = if removed { old } else { new };
                let anchor = at.zip(self.ready()).map(|(line, candidate)| LineRef {
                    file: path.clone(),
                    line,
                    commit: candidate.commit.clone(),
                    removed,
                });
                let picked = anchor.is_some() && self.line == anchor;
                let (mark, bg) = match kind {
                    LineKind::Added => ("+", gpui::rgba(0x2ea04326)),
                    LineKind::Removed => ("\u{2212}", gpui::rgba(0xf8514926)),
                    LineKind::Context => (" ", gpui::rgba(0x00000000)),
                };
                let number = |n: Option<u32>| {
                    div()
                        .flex_none()
                        .w(px(42.))
                        .text_color(theme::dim())
                        .child(n.map(|n| n.to_string()).unwrap_or_default())
                };
                let selector = match (removed, at) {
                    (true, Some(n)) => format!("review-removed-{path}-{n}"),
                    _ => format!("review-line-{path}-{}", new.unwrap_or(0)),
                };
                let key = (path.clone(), at.unwrap_or(0), removed);
                let (pieces, hidden) = self.drawn(&text, &key);
                let rows: Vec<_> = pieces
                    .into_iter()
                    .enumerate()
                    .map(|(k, piece)| {
                        let row_selector = format!("{selector}-row-{k}");
                        let first = k == 0;
                        mono()
                            .debug_selector(move || row_selector.clone())
                            .w_full()
                            .flex()
                            .child(number(old.filter(|_| first)))
                            .child(number(new.filter(|_| first)))
                            .child(div().flex_none().w(px(14.)).child(if first {
                                mark
                            } else {
                                " "
                            }))
                            .child(text_of(piece))
                    })
                    .collect();
                let line = div()
                    .id(("review-line", i))
                    .debug_selector(move || selector.clone())
                    .w_full()
                    .flex()
                    .flex_col()
                    .px(px(14.))
                    .bg(if picked { theme::selected() } else { bg })
                    .text_color(theme::body())
                    .children(rows);
                let line = match anchor {
                    Some(at) => {
                        line.cursor_pointer()
                            .hover(|s| s.bg(theme::hover()))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.pick(at.clone(), window, cx)
                            }))
                            .into_any_element()
                    }
                    None => line.into_any_element(),
                };
                if hidden == 0 {
                    return line;
                }
                let more_selector = format!("review-show-all-{}-{}", key.0, key.1);
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(line)
                    .child(
                        div().w_full().pl(px(LINE_INSET)).bg(bg).child(
                            widgets::icon_button(
                                ("review-show-all", i),
                                format!("Show all: {hidden} more characters"),
                                false,
                            )
                            .debug_selector(move || more_selector.clone())
                            .size(px(20.))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.show_all(key.clone(), cx)),
                            )
                            .child(drawn(MORE, 14.)),
                        ),
                    )
                    .into_any_element()
            }
            Row::Comment {
                who,
                mine,
                body,
                moved,
            } => div()
                .w_full()
                .pl(px(112.))
                .pr(px(14.))
                .py(px(4.))
                .child(
                    div()
                        .debug_selector(|| "review-comment".into())
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(px(10.))
                        .bg(if mine { theme::mine() } else { theme::theirs() })
                        .text_size(px(theme::TEXT))
                        .text_color(theme::text())
                        .child(
                            div()
                                .text_size(px(theme::TINY))
                                .text_color(theme::muted())
                                .child(select::text(match &moved {
                                    Some(m) => format!("{who} \u{b7} {m}"),
                                    None => who.clone(),
                                })),
                        )
                        .child(self.comment_body(i, &body, cx)),
                )
                .into_any_element(),
        }
    }
}

const MORE: &str = r#"<circle cx="5.5" cy="12" r="1.2"/><circle cx="12" cy="12" r="1.2"/><circle cx="18.5" cy="12" r="1.2"/>"#;
const PREVIOUS: &str = r#"<path d="M14.5 6l-6 6 6 6"/>"#;
const NEXT: &str = r#"<path d="M9.5 6l6 6-6 6"/>"#;

const LINE_INSET: f32 = 14. * 2. + 42. * 2. + 14.;

const COLUMNS_BEFORE_LAYOUT: usize = 60;

fn head(text: &'static str) -> gpui::Div {
    div()
        .pt(px(10.))
        .text_size(px(theme::TINY))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::dim())
        .child(text.to_uppercase())
}

fn input_box(id: &'static str, input: &Entity<TextInput>) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .w_full()
        .px(px(10.))
        .py(px(7.))
        .rounded(px(10.))
        .bg(gpui::rgb(0x18181a))
        .cursor_text()
        .child(input.clone())
}

impl Render for ReviewView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.columns(window) {
            Some(columns) if columns != self.columns => {
                self.columns = columns;
                self.list.remeasure();
            }
            Some(_) => {}
            None => window.request_animation_frame(),
        }
        let Some(m) = self.model.clone() else {
            return div()
                .size_full()
                .p(px(18.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .text_size(px(theme::TEXT))
                .text_color(theme::dim())
                .child("This merge is not waiting any more: it landed or went back.")
                .child(
                    widgets::button("review-task", "Open the task")
                        .debug_selector(|| "review-task".into())
                        .on_click(cx.listener(|this, _, _, cx| cx.emit(Open::Task(this.task)))),
                )
                .into_any_element();
        };
        let checks = m.checks.iter().enumerate().map(|(i, c)| {
            let tail: Vec<String> = c
                .output
                .lines()
                .rev()
                .take(if c.passed { 3 } else { 14 })
                .map(str::to_owned)
                .collect();
            div()
                .debug_selector(move || format!("review-check-{i}"))
                .flex()
                .flex_col()
                .gap(px(4.))
                .px(px(10.))
                .py(px(8.))
                .rounded(px(10.))
                .bg(theme::raised())
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .text_size(px(theme::SMALL))
                        .child(widgets::dot(
                            7.,
                            if c.passed {
                                theme::live()
                            } else {
                                theme::error()
                            },
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_color(theme::text())
                                .child(select::text(c.words.clone())),
                        ),
                )
                .when(!tail.is_empty(), |d| {
                    d.child(
                        div()
                            .px(px(8.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .bg(gpui::rgb(0x111113))
                            .font_family(theme::MONO)
                            .text_size(px(theme::TINY))
                            .text_color(theme::muted())
                            .children(tail.into_iter().rev().map(|l| div().child(select::text(l)))),
                    )
                })
                .when_some(c.log.clone(), |d, (file, name)| {
                    d.child(div().text_size(px(theme::TINY)).child(self.link(
                        format!("review-check-log-{i}"),
                        name,
                        Some(Open::File(FileTarget::Upload {
                            project: self.project,
                            file,
                        })),
                        cx,
                    )))
                })
        });
        let ready = self.ready().cloned();
        let approval = ready.as_ref().and_then(|c| self.held_for(c, cx));
        let page_bar = match &self.diff {
            Some(Ok(d)) => {
                let (page, pages) = (d.page, d.pages);
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(theme::SMALL))
                    .text_color(theme::muted())
                    .child(
                        div()
                            .debug_selector(|| "review-summary".into())
                            .flex_1()
                            .child(summary(d)),
                    )
                    .when(page > 0, |b| {
                        b.child(
                            widgets::icon_button("review-prev", "Previous page", false)
                                .debug_selector(|| "review-prev".into())
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.load(page - 1, cx)),
                                )
                                .child(drawn(PREVIOUS, 14.)),
                        )
                    })
                    .when(page + 1 < pages, |b| {
                        b.child(
                            widgets::icon_button("review-next", "Next page", false)
                                .debug_selector(|| "review-next".into())
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.load(page + 1, cx)),
                                )
                                .child(drawn(NEXT, 14.)),
                        )
                    })
                    .into_any_element()
            }
            Some(Err(why)) => {
                let page = self.page;
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(theme::SMALL))
                    .text_color(theme::dim())
                    .child(
                        div()
                            .debug_selector(|| "review-diff-error".into())
                            .child(why.clone()),
                    )
                    .child(
                        widgets::button("review-retry", "Read diff again")
                            .debug_selector(|| "review-retry".into())
                            .on_click(cx.listener(move |this, _, _, cx| this.load(page, cx))),
                    )
                    .into_any_element()
            }
            None => div()
                .text_size(px(theme::SMALL))
                .text_color(theme::dim())
                .child(if self.candidate.is_some() {
                    "Reading the diff\u{2026}"
                } else {
                    "The diff is being prepared."
                })
                .into_any_element(),
        };
        let picked: Option<SharedString> = self.line.as_ref().map(|at| {
            let (f, n) = (&at.file, at.line);
            if at.removed {
                format!("On {f}, removed line {n}: it goes to the agent that removed it")
            } else {
                format!("On {f}, line {n}: it goes to the agent that wrote it")
            }
            .into()
        });
        let send_back = self.candidate.clone().filter(|_| m.can_send_back);
        let side = div()
            .flex_none()
            .w(px(340.))
            .h_full()
            .id("review-side")
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(14.))
            .child(head("Checks"))
            .when(m.checks.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(theme::SMALL))
                        .text_color(theme::dim())
                        .child("No check ran on this merge."),
                )
            })
            .children(checks)
            .child(head("Evidence"))
            .child(
                div()
                    .text_size(px(theme::SMALL))
                    .text_color(theme::body())
                    .children(if m.evidence.is_empty() {
                        vec![
                            div()
                                .text_color(theme::dim())
                                .child("No recording.")
                                .into_any_element(),
                        ]
                    } else {
                        m.evidence
                            .iter()
                            .map(|(file, name)| {
                                self.link(
                                    format!("review-evidence-{file}"),
                                    name.clone(),
                                    Some(Open::File(FileTarget::Upload {
                                        project: self.project,
                                        file: *file,
                                    })),
                                    cx,
                                )
                            })
                            .collect()
                    }),
            )
            .children(m.report.as_deref().map(|report| {
                let body =
                    crate::refs::parse(&self.session, self.project, self.file_from(cx), report, cx);
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(head("The report"))
                    .child(
                        div()
                            .text_size(px(theme::SMALL))
                            .text_color(theme::body())
                            .debug_selector(|| "review-report".into())
                            .child(body.render_with_refs(
                                &"review-report".into(),
                                crate::tabs::opens_refs(cx),
                            )),
                    )
            }))
            .when_some(picked, |d, words| {
                d.child(head("Comment on a line"))
                    .child(
                        div()
                            .debug_selector(|| "review-picked".into())
                            .text_size(px(theme::TINY))
                            .text_color(theme::muted())
                            .child(words),
                    )
                    .child(input_box("review-comment-input", &self.comment))
                    .when(ready.is_some(), |d| {
                        d.child(div().flex().justify_end().child(widgets::send_button(
                            "review-comment-send",
                            "Comment on this line",
                            self.is_working(),
                            cx.listener(|this, _, _, cx| this.post(cx)),
                        )))
                    })
            })
            .when(send_back.is_some(), |d| {
                d.child(head("Send back"))
                    .child(input_box("review-note", &self.note))
            });
        let actions = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .when_some(ready.zip(approval), |d, (candidate, action)| {
                d.child(
                    glass::primary("review-approve", "Approve")
                        .selector("review-approve")
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.approve(&candidate, action, cx)),
                        ),
                )
            })
            .when_some(send_back, |d, candidate| {
                d.child(
                    widgets::button("review-send-back", "Send back")
                        .debug_selector(|| "review-send-back".into())
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.send_back(&candidate, cx)),
                        ),
                )
            })
            .when(m.can_check_again, |d| {
                d.child(
                    widgets::button("review-check-again", "Check again")
                        .debug_selector(|| "review-check-again".into())
                        .on_click(cx.listener(|this, _, _, cx| this.check_again(cx))),
                )
            })
            .children(self.outcome.as_ref().map(notice::line));
        div()
            .debug_selector(|| "review".into())
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(16.))
                    .py(px(10.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .debug_selector(|| "review-title".into())
                                    .text_size(px(theme::ROW_TEXT))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::text())
                                    .child(format!("Review \u{b7} {}", m.title)),
                            )
                            .child(
                                div()
                                    .debug_selector(|| "review-status".into())
                                    .text_size(px(theme::TINY))
                                    .text_color(theme::ask())
                                    .child(m.status.clone()),
                            ),
                    )
                    .child(actions),
            )
            .child(
                div().flex_1().min_h_0().flex().child(side).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .flex_col()
                        .child(div().flex_none().px(px(14.)).py(px(8.)).child(page_bar))
                        .child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .debug_selector(|| "review-diff-pane".into())
                                .child(
                                    list(
                                        self.list.clone(),
                                        cx.processor(|this, i: usize, _, cx| this.row(i, cx)),
                                    )
                                    .size_full(),
                                ),
                        ),
                ),
            )
            .into_any_element()
    }
}
