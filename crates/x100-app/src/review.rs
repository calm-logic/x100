use std::collections::BTreeSet;

use crate::zoom::px;
use gpui::{
    Context, Entity, EventEmitter, FontWeight, ListAlignment, ListState, SharedString,
    Subscription, Window, div, list, prelude::*,
};
use x100_client::Change;
use x100_client::review::{Review, Row, rows, summary, wrap};
use x100_core::action::Decision;
use x100_core::comment::LineRef;
use x100_core::fold::{ProjectPart, Record};
use x100_core::id::{ProjectId, TaskId};
use x100_core::review::{LineKind, MergeDiff};

use crate::chat::icons::drawn;
use crate::input::{InputEvent, TextInput};
use crate::notice::{self, Outcome};
use crate::select;
use crate::session::{Session, SessionEvent};
use crate::{glass, theme, widgets};

pub enum ReviewEvent {
    Close,
    OpenRef(crate::markdown::Ref),
}

pub struct ReviewView {
    session: Entity<Session>,
    project: ProjectId,
    task: TaskId,
    model: Option<Review>,
    diff: Option<Result<MergeDiff, String>>,
    page: usize,
    rows: Vec<Row>,
    parsed: std::collections::HashMap<usize, crate::markdown::Markdown>,
    list: ListState,
    line: Option<(String, u32, bool)>,
    columns: usize,
    whole: BTreeSet<(String, u32, bool)>,
    comment: Entity<TextInput>,
    note: Entity<TextInput>,
    outcome: Option<Outcome>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ReviewEvent> for ReviewView {}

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
                            || changes.parts.contains(&ProjectPart::HeldActions)) =>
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
            diff: None,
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

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn picked(&self) -> Option<&(String, u32, bool)> {
        self.line.as_ref()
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

    fn candidate(&self, cx: &Context<Self>) -> Option<String> {
        let task = self.task;
        self.session
            .read(cx)
            .project(self.project, |p, _| {
                p.task_merge(task)
                    .and_then(|v| v.candidate.map(|c| c.0.clone()))
            })
            .flatten()
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let task = self.task;
        self.model = self
            .session
            .read(cx)
            .project(self.project, |p, _| Review::read(p, task))
            .flatten();
        let shown = match &self.diff {
            Some(Ok(d)) => Some(d.commit.0.clone()),
            _ => None,
        };
        let now = self.candidate(cx);
        if now.is_some() && now != shown {
            self.load(self.page.min(1_000), cx);
        } else {
            self.lay_out(cx);
        }
        cx.notify();
    }

    pub fn load(&mut self, page: usize, cx: &mut Context<Self>) {
        let client = self.session.read(cx).client().clone();
        let (project, task) = (self.project, self.task);
        notice::run(
            cx,
            async move { client.merge_diff(project, task, page).await },
            move |this, result, cx| {
                this.page = page;
                this.diff = Some(result.map_err(|e| match e {
                    Outcome::Failed(t) | Outcome::Unavailable(t) => t,
                    Outcome::Working => String::new(),
                }));
                this.lay_out(cx);
                cx.notify();
            },
        );
    }

    fn lay_out(&mut self, cx: &mut Context<Self>) {
        let Some(Ok(diff)) = &self.diff else {
            return;
        };
        let rows = self
            .session
            .read(cx)
            .project(self.project, |p, _| rows(p, diff))
            .unwrap_or_default();
        if rows != self.rows {
            self.list.reset(rows.len());
            self.rows = rows;
            self.parsed.clear();
        }
    }

    pub fn pick(
        &mut self,
        file: String,
        line: u32,
        removed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.line = Some((file, line, removed));
        window.focus(
            &gpui::Focusable::focus_handle(self.comment.read(cx), cx),
            cx,
        );
        cx.notify();
    }

    pub fn post(&mut self, cx: &mut Context<Self>) {
        let body = self.comment.read(cx).text().trim().to_owned();
        let (Some((file, line, removed)), Some(Ok(diff))) = (self.line.clone(), &self.diff) else {
            return;
        };
        if body.is_empty() {
            return;
        }
        let at = LineRef {
            file,
            line,
            commit: diff.commit.clone(),
            removed,
        };
        let client = self.session.read(cx).client().clone();
        let (project, task) = (self.project, self.task);
        self.outcome = Some(Outcome::Working);
        cx.notify();
        notice::run(
            cx,
            async move { client.comment_on_line(project, task, at, body).await },
            |this, result, cx| {
                this.outcome = result.err();
                if this.outcome.is_none() {
                    this.comment.update(cx, |i, cx| i.set_text("", cx));
                    this.line = None;
                }
                cx.notify();
            },
        );
    }

    pub fn approve(&mut self, cx: &mut Context<Self>) {
        let Some(action) = self.model.as_ref().and_then(|m| m.held) else {
            return;
        };
        let client = self.session.read(cx).client().clone();
        let project = self.project;
        self.run(
            async move {
                client
                    .decide_action(project, action, Decision::Approved)
                    .await
            },
            cx,
        );
    }

    pub fn send_back(&mut self, cx: &mut Context<Self>) {
        let note = self.note.read(cx).text().trim().to_owned();
        let client = self.session.read(cx).client().clone();
        let (project, task) = (self.project, self.task);
        self.run(
            async move { client.send_back(project, task, note).await },
            cx,
        );
    }

    pub fn check_again(&mut self, cx: &mut Context<Self>) {
        let client = self.session.read(cx).client().clone();
        let (project, task) = (self.project, self.task);
        self.run(async move { client.check_again(project, task).await }, cx);
    }

    fn run(
        &mut self,
        request: impl std::future::Future<Output = Result<(), x100_client::ClientError>> + 'static,
        cx: &mut Context<Self>,
    ) {
        self.outcome = Some(Outcome::Working);
        cx.notify();
        notice::run(cx, request, |this, result, cx| {
            this.outcome = result.err();
            cx.notify();
        });
    }

    fn comment_body(&mut self, i: usize, body: &str, cx: &mut Context<Self>) -> gpui::AnyElement {
        let id: SharedString = format!("review-comment-md-{i}").into();
        let this = cx.entity().downgrade();
        let (session, project) = (&self.session, self.project);
        self.parsed
            .entry(i)
            .or_insert_with(|| {
                crate::refs::parse(session, project, x100_proto::FileFrom::Main, body, cx)
            })
            .render_with_refs(
                &id,
                std::rc::Rc::new(move |found, _, cx| {
                    let _ = this.update(cx, |_, cx| cx.emit(ReviewEvent::OpenRef(found)));
                }),
            )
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
                                .child(select::text(path)),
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
                let picked =
                    at.is_some_and(|n| self.line.as_ref() == Some(&(path.clone(), n, removed)));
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
                let line = match at {
                    Some(n) => line
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::hover()))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.pick(path.clone(), n, removed, window, cx)
                        }))
                        .into_any_element(),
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
                    widgets::button("review-back", "Back to the tasks")
                        .debug_selector(|| "review-back".into())
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(ReviewEvent::Close))),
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
                .when_some(c.log.clone(), |d, (_, name)| {
                    d.child(
                        div()
                            .debug_selector(move || format!("review-check-log-{i}"))
                            .text_size(px(theme::TINY))
                            .text_color(theme::dim())
                            .child(select::text(format!(
                                "The whole of it is {name}, in Files."
                            ))),
                    )
                })
        });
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
            Some(Err(why)) => div()
                .text_size(px(theme::SMALL))
                .text_color(theme::dim())
                .child(why.clone())
                .into_any_element(),
            None => div()
                .text_size(px(theme::SMALL))
                .text_color(theme::dim())
                .child("Reading the diff\u{2026}")
                .into_any_element(),
        };
        let picked: Option<SharedString> = self.line.as_ref().map(|(f, n, removed)| {
            if *removed {
                format!("On {f}, removed line {n}: it goes to the agent that removed it")
            } else {
                format!("On {f}, line {n}: it goes to the agent that wrote it")
            }
            .into()
        });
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
                        vec![div().text_color(theme::dim()).child("No recording.")]
                    } else {
                        m.evidence
                            .iter()
                            .map(|(_, name)| div().child(format!("\u{25b6} {name}")))
                            .collect()
                    }),
            )
            .children(m.report.clone().map(|r| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(head("The report"))
                    .child(
                        div()
                            .text_size(px(theme::SMALL))
                            .text_color(theme::body())
                            .child(select::text(r)),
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
                    .child(
                        div().flex().justify_end().child(
                            glass::primary("review-comment-send", "Comment")
                                .selector("review-comment-send")
                                .on_click(cx.listener(|this, _, _, cx| this.post(cx))),
                        ),
                    )
            })
            .when(m.can_send_back, |d| {
                d.child(head("Send back"))
                    .child(input_box("review-note", &self.note))
            });
        let actions = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .when(m.held.is_some(), |d| {
                d.child(
                    glass::primary("review-approve", "Approve")
                        .selector("review-approve")
                        .on_click(cx.listener(|this, _, _, cx| this.approve(cx))),
                )
            })
            .when(m.can_send_back, |d| {
                d.child(
                    widgets::button("review-send-back", "Send back")
                        .debug_selector(|| "review-send-back".into())
                        .on_click(cx.listener(|this, _, _, cx| this.send_back(cx))),
                )
            })
            .when(m.can_check_again, |d| {
                d.child(
                    widgets::button("review-check-again", "Check again")
                        .debug_selector(|| "review-check-again".into())
                        .on_click(cx.listener(|this, _, _, cx| this.check_again(cx))),
                )
            })
            .children(self.outcome.as_ref().map(notice::line))
            .child(
                widgets::round_button("review-close", "\u{d7}")
                    .debug_selector(|| "review-close".into())
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ReviewEvent::Close))),
            );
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
