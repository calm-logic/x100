use std::collections::BTreeSet;
use std::ops::Range;

use gpui::{
    AnyElement, Context, Entity, EventEmitter, FocusHandle, FontWeight, KeyDownEvent,
    ListAlignment, ListOffset, ListState, Role, SharedString, Subscription, Task, Window, div,
    list, prelude::*, uniform_list,
};
use serde::{Deserialize, Serialize};
use x100_client::ClientError;
use x100_client::review::{Row, change_rows, counts, total, wrap};
use x100_core::git::{CommitId, CommitSummary, HISTORY_PAGE};
use x100_core::id::ProjectId;
use x100_core::review::{Changed, LineKind};
use x100_proto::{CommitDiff, History, ReadCommit, ReadHistory};

use crate::chat::icons::drawn;
use crate::diff::{self, COLUMNS_BEFORE_LAYOUT, LINE_INSET, MORE, NEXT, PREVIOUS};
use crate::listbox::{self, Choice};
use crate::notice::{self, Outcome};
use crate::session::{Session, SessionEvent};
use crate::tabs::Open;
use crate::zoom::px;
use crate::{select, theme, widgets, words};

const ROW: f32 = 28.;
const SCROLL_LINE: f32 = 40.;
const OVERDRAW: f32 = 1200.;
const REFRESH: &str = r#"<path d="M20 11a8 8 0 1 0-2.3 6.3M20 4.5V11h-6.5"/>"#;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitPlace {
    History,
    Commit(CommitId),
}

pub fn short(commit: &CommitId) -> &str {
    commit.0.get(..8).unwrap_or(&commit.0)
}

#[derive(Default)]
struct Log {
    head: Option<CommitId>,
    commits: Vec<CommitSummary>,
    more: bool,
    choice: Choice,
    outcome: Option<Outcome>,
    is_stale: bool,
    read: Option<Task<()>>,
}

impl Log {
    fn rows(&self) -> usize {
        self.commits.len() + usize::from(self.more)
    }

    fn take(&mut self, read: History) {
        let chosen = self.commits.get(self.choice.at()).map(|c| c.commit.clone());
        self.head = Some(read.head);
        self.more = read.more;
        if read.skip > 0 {
            self.commits.extend(read.commits);
            return;
        }
        self.commits = read.commits;
        let at = chosen
            .and_then(|id| self.commits.iter().position(|c| c.commit == id))
            .unwrap_or(0);
        self.choice.choose(at);
    }
}

#[derive(Debug, Clone)]
enum Line {
    Summary,
    Changed(usize),
    Diff(Row),
}

type LineKey = (String, u32, bool);

struct Page {
    commit: CommitId,
    page: usize,
    diff: Option<CommitDiff>,
    outcome: Option<Outcome>,
    lines: Vec<Line>,
    list: ListState,
    whole: BTreeSet<LineKey>,
    columns: usize,
    _read: Task<()>,
}

impl Page {
    fn take(&mut self, diff: CommitDiff) {
        self.lines = std::iter::once(Line::Summary)
            .chain((0..diff.changed.len()).map(Line::Changed))
            .chain(
                change_rows(&diff.changed, &diff.files)
                    .into_iter()
                    .map(Line::Diff),
            )
            .collect();
        self.list.reset(self.lines.len());
        self.diff = Some(diff);
    }

    fn reveal(&self, path: &str) {
        let at = self
            .lines
            .iter()
            .position(|line| matches!(line, Line::Diff(Row::File { path: of, .. }) if of == path));
        if let Some(item_ix) = at {
            self.list.scroll_to(ListOffset {
                item_ix,
                offset_in_item: px(0.),
            });
        }
    }

    fn scroll(&self, key: &str) -> bool {
        let page = (self.list.viewport_bounds().size.height * 0.9).min(px(OVERDRAW));
        match key {
            "down" => self.list.scroll_by(px(SCROLL_LINE)),
            "up" => self.list.scroll_by(-px(SCROLL_LINE)),
            "pagedown" | "space" => self.list.scroll_by(page),
            "pageup" => self.list.scroll_by(-page),
            "home" => self.list.scroll_to(ListOffset::default()),
            "end" => self.list.scroll_to_end(),
            _ => return false,
        }
        true
    }
}

pub struct GitView {
    session: Entity<Session>,
    project: ProjectId,
    log: Log,
    shown: Option<Page>,
    focus: FocusHandle,
    takes_focus: bool,
    _subscription: Subscription,
}

impl EventEmitter<Open> for GitView {}

impl GitView {
    pub fn new(
        session: Entity<Session>,
        project: ProjectId,
        place: GitPlace,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| match event {
            SessionEvent::FilesMoved(moved) if moved.reaches(this.project) => {
                this.log.is_stale = true;
                this.freshen(cx);
            }
            _ => {}
        });
        let mut view = Self {
            session,
            project,
            log: Log {
                is_stale: true,
                ..Log::default()
            },
            shown: None,
            focus: cx.focus_handle().tab_index(0).tab_stop(true),
            takes_focus: false,
            _subscription: subscription,
        };
        view.show(place, cx);
        view
    }

    pub fn turn_to(&mut self, place: GitPlace, cx: &mut Context<Self>) {
        self.takes_focus = true;
        self.show(place, cx);
    }

    pub fn place(&self) -> GitPlace {
        match &self.shown {
            Some(page) => GitPlace::Commit(page.commit.clone()),
            None => GitPlace::History,
        }
    }

    pub fn commits(&self) -> &[CommitSummary] {
        &self.log.commits
    }

    pub fn chosen(&self) -> Option<&CommitSummary> {
        self.log.commits.get(self.log.choice.at())
    }

    pub fn diff(&self) -> Option<&CommitDiff> {
        self.shown.as_ref()?.diff.as_ref()
    }

    pub fn outcome(&self) -> Option<&Outcome> {
        match &self.shown {
            Some(page) => page.outcome.as_ref(),
            None => self.log.outcome.as_ref(),
        }
    }

    fn show(&mut self, place: GitPlace, cx: &mut Context<Self>) {
        match place {
            GitPlace::History => {
                self.shown = None;
                self.freshen(cx);
            }
            GitPlace::Commit(id) => {
                let is_here = self.shown.as_ref().is_some_and(|page| {
                    page.commit == id && matches!(page.outcome, None | Some(Outcome::Working))
                });
                if !is_here {
                    self.read_commit(id, 0, cx);
                }
            }
        }
        cx.notify();
    }

    fn freshen(&mut self, cx: &mut Context<Self>) {
        let is_paged = self.log.commits.len() > HISTORY_PAGE as usize;
        if self.shown.is_none() && self.log.is_stale && self.log.read.is_none() && !is_paged {
            self.read_history(None, 0, cx);
        }
    }

    fn read_history(&mut self, head: Option<CommitId>, skip: u32, cx: &mut Context<Self>) {
        if skip == 0 {
            self.log.is_stale = false;
        }
        self.log.outcome = Some(Outcome::Working);
        let client = self.session.read(cx).client().clone();
        let asked = ReadHistory {
            project: self.project,
            head,
            skip,
        };
        self.log.read = Some(cx.spawn(async move |this, cx| {
            let read = client.request(asked).await;
            let _ = this.update(cx, |view, cx| {
                view.log.read = None;
                view.log.outcome = failure(&read);
                if let Ok(read) = read {
                    view.log.take(read);
                    view.freshen(cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.read_history(None, 0, cx);
    }

    fn older(&mut self, cx: &mut Context<Self>) {
        if self.log.read.is_some() {
            return;
        }
        let skip = u32::try_from(self.log.commits.len()).unwrap_or(u32::MAX);
        self.read_history(self.log.head.clone(), skip, cx);
    }

    fn read_commit(&mut self, commit: CommitId, page: usize, cx: &mut Context<Self>) {
        let client = self.session.read(cx).client().clone();
        let asked = ReadCommit {
            project: self.project,
            commit: commit.clone(),
            page,
        };
        let read = cx.spawn(async move |this, cx| {
            let read = client.request(asked).await;
            let _ = this.update(cx, |view, cx| {
                let Some(shown) = &mut view.shown else {
                    return;
                };
                shown.outcome = failure(&read);
                if let Ok(diff) = read {
                    shown.take(diff);
                }
                cx.notify();
            });
        });
        self.shown = Some(Page {
            commit,
            page,
            diff: None,
            outcome: Some(Outcome::Working),
            lines: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, px(OVERDRAW)),
            whole: BTreeSet::new(),
            columns: COLUMNS_BEFORE_LAYOUT,
            _read: read,
        });
        cx.notify();
    }

    fn turn_page(&mut self, page: usize, cx: &mut Context<Self>) {
        if let Some(shown) = &self.shown {
            self.read_commit(shown.commit.clone(), page, cx);
        }
    }

    fn open(&mut self, at: usize, cx: &mut Context<Self>) {
        if at >= self.log.rows() {
            return;
        }
        self.log.choice.choose(at);
        cx.notify();
        match self.log.commits.get(at) {
            Some(c) => cx.emit(Open::Git(GitPlace::Commit(c.commit.clone()))),
            None => self.older(cx),
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = listbox::plain_key(event) else {
            return;
        };
        if matches!(key, "enter" | "space") && !self.focus.is_focused(window) {
            return;
        }
        let is_used = match &self.shown {
            Some(_) if matches!(key, "escape" | "backspace") => {
                cx.emit(Open::Git(GitPlace::History));
                true
            }
            Some(page) => page.scroll(key),
            None if key == "enter" => {
                self.open(self.log.choice.at(), cx);
                true
            }
            None => {
                let count = self.log.rows();
                self.log.choice.step(key, count)
            }
        };
        if is_used {
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn history(&self, cx: &mut Context<Self>) -> AnyElement {
        let count = self.log.rows();
        let rows = uniform_list(
            "git-commits",
            count,
            cx.processor(|this, range: Range<usize>, _, cx| {
                range.map(|at| this.commit_row(at, cx)).collect::<Vec<_>>()
            }),
        )
        .track_scroll(self.log.choice.scroll())
        .size_full();
        listbox::pane(div().id("git-history"), &self.focus)
            .debug_selector(|| "git-history".into())
            .role(Role::ListBox)
            .aria_label("Commits on main")
            .on_key_down(cx.listener(Self::key))
            .flex_1()
            .min_h_0()
            .px(px(6.))
            .py(px(4.))
            .child(rows)
            .into_any_element()
    }

    fn commit_row(&self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let (count, is_chosen) = (self.log.rows(), at == self.log.choice.at());
        let Some(c) = self.log.commits.get(at) else {
            return listbox::option("git-older", "Older commits".into(), (at, count), is_chosen)
                .debug_selector(|| "git-older".into())
                .h(px(ROW))
                .px(px(8.))
                .rounded(px(6.))
                .on_click(cx.listener(move |this, _, _, cx| this.open(at, cx)))
                .child("Older commits")
                .into_any_element();
        };
        let when = words::when(c.at, words::now(), &words::local_zone());
        let label = format!("{} {}, {}, {when}", short(&c.commit), c.subject, c.author);
        let selector = format!("git-commit-{}", short(&c.commit));
        let cell = |text: String| {
            div()
                .flex_none()
                .max_w(px(130.))
                .text_size(px(theme::TINY))
                .text_color(theme::muted())
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .child(text)
        };
        listbox::option(
            ("git-commit", at),
            SharedString::from(label),
            (at, count),
            is_chosen,
        )
        .debug_selector(move || selector.clone())
        .h(px(ROW))
        .px(px(8.))
        .gap(px(10.))
        .rounded(px(6.))
        .on_click(cx.listener(move |this, _, _, cx| this.open(at, cx)))
        .child(cell(short(&c.commit).to_owned()).font_family(theme::MONO))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .child(c.subject.clone()),
        )
        .child(cell(c.author.clone()))
        .child(cell(when))
        .into_any_element()
    }

    fn header(&self, cx: &mut Context<Self>) -> AnyElement {
        let bar = div()
            .debug_selector(|| "git-header".into())
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(12.))
            .py(px(8.))
            .border_b_1()
            .border_color(theme::line());
        let title = |text: String, under: String| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(theme::TEXT))
                        .text_color(theme::text())
                        .child(text),
                )
                .child(
                    div()
                        .debug_selector(|| "git-under".into())
                        .text_size(px(theme::TINY))
                        .text_color(theme::muted())
                        .child(under),
                )
        };
        let icon = |id: &'static str, tip: &'static str, paths: &'static str| {
            widgets::reachable(widgets::icon_button(id, tip, false))
                .debug_selector(move || id.into())
                .child(drawn(paths, 15.))
        };
        let Some(page) = &self.shown else {
            let at = match &self.log.head {
                Some(head) => format!("main at {}", short(head)),
                None => "main".to_owned(),
            };
            return bar
                .child(title("Git history".into(), at))
                .child(
                    icon("git-refresh", "Read the history again", REFRESH)
                        .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                )
                .into_any_element();
        };
        let (at, pages) = (page.page, page.diff.as_ref().map_or(1, |d| d.pages));
        let under = page
            .diff
            .as_ref()
            .map(|d| total(d.total, d.page, d.pages))
            .unwrap_or_default();
        bar.child(
            icon("git-back", "Back to the Git history", PREVIOUS)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(Open::Git(GitPlace::History)))),
        )
        .child(title(format!("Commit {}", short(&page.commit)), under))
        .when(at > 0, |d| {
            d.child(
                icon("git-prev", "Previous page", PREVIOUS)
                    .on_click(cx.listener(move |this, _, _, cx| this.turn_page(at - 1, cx))),
            )
        })
        .when(at + 1 < pages, |d| {
            d.child(
                icon("git-next", "Next page", NEXT)
                    .on_click(cx.listener(move |this, _, _, cx| this.turn_page(at + 1, cx))),
            )
        })
        .into_any_element()
    }

    fn retry(&mut self, cx: &mut Context<Self>) {
        match &self.shown {
            Some(page) => self.turn_page(page.page, cx),
            None => self.refresh(cx),
        }
    }

    fn outcome_line(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let outcome = self.outcome()?;
        let is_reading = *outcome == Outcome::Working;
        let has_content = match &self.shown {
            Some(page) => page.diff.is_some(),
            None => !self.log.commits.is_empty(),
        };
        if is_reading && has_content {
            return None;
        }
        let line = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(14.))
            .py(px(10.));
        if is_reading {
            let reading = match self.shown {
                Some(_) => "Reading the commit\u{2026}",
                None => "Reading the history\u{2026}",
            };
            return Some(line.child(note(reading)).into_any_element());
        }
        Some(
            line.debug_selector(|| "git-refused".into())
                .child(notice::line(outcome))
                .child(
                    widgets::reachable(widgets::button("git-retry", "Try again"))
                        .debug_selector(|| "git-retry".into())
                        .on_click(cx.listener(|this, _, _, cx| this.retry(cx))),
                )
                .into_any_element(),
        )
    }

    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let page = self.shown.as_mut()?;
        let label = format!("Commit {}", short(&page.commit));
        match diff::columns(&page.list, window) {
            Some(columns) if columns != page.columns => {
                page.columns = columns;
                page.list.remeasure();
            }
            Some(_) => {}
            None => window.request_animation_frame(),
        }
        let lines = list(
            page.list.clone(),
            cx.processor(|this, at: usize, _, cx| this.line(at, cx)),
        )
        .size_full();
        Some(
            listbox::pane(div().id("git-diff"), &self.focus)
                .debug_selector(|| "git-diff".into())
                .role(Role::Document)
                .aria_label(label)
                .on_key_down(cx.listener(Self::key))
                .flex_1()
                .min_h_0()
                .child(lines)
                .into_any_element(),
        )
    }

    fn line(&self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some((page, diff)) = self
            .shown
            .as_ref()
            .and_then(|page| Some((page, page.diff.as_ref()?)))
        else {
            return div().into_any_element();
        };
        match page.lines.get(at).cloned() {
            Some(Line::Summary) => summary(diff, cx),
            Some(Line::Changed(i)) => diff
                .changed
                .get(i)
                .map_or_else(|| div().into_any_element(), |c| changed_row(i, c, cx)),
            Some(Line::Diff(row)) => diff_row(page, at, row, cx),
            None => div().into_any_element(),
        }
    }

    fn show_all(&mut self, key: LineKey, cx: &mut Context<Self>) {
        if let Some(page) = &mut self.shown {
            page.whole.insert(key);
            page.list.remeasure();
            cx.notify();
        }
    }
}

fn failure<T>(read: &Result<T, ClientError>) -> Option<Outcome> {
    read.as_ref().err().map(Outcome::of)
}

fn note(text: &'static str) -> gpui::Div {
    div()
        .text_size(px(theme::SMALL))
        .text_color(theme::muted())
        .child(text)
}

fn summary(diff: &CommitDiff, cx: &mut Context<GitView>) -> AnyElement {
    let c = &diff.commit;
    let is_merge = c.parents.len() > 1;
    let small = || {
        div()
            .text_size(px(theme::TINY))
            .text_color(theme::muted())
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
    };
    let when = words::when_full(c.at, &words::local_zone());
    let parents = c.parents.iter().map(|parent| {
        let id = format!("git-parent-{}", short(parent));
        let place = GitPlace::Commit(parent.clone());
        widgets::reachable(widgets::tipped(
            widgets::clickable(id.clone()),
            format!("Open commit {}", short(parent)).into(),
        ))
        .debug_selector(move || id.clone())
        .font_family(theme::MONO)
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(Open::Git(place.clone()))))
        .child(short(parent).to_owned())
    });
    div()
        .debug_selector(|| "git-summary".into())
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.))
        .px(px(14.))
        .py(px(12.))
        .child(
            div()
                .text_size(px(theme::TEXT))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text())
                .child(select::text(c.subject.clone())),
        )
        .when(!diff.message.trim().is_empty(), |d| {
            d.child(
                div()
                    .debug_selector(|| "git-message".into())
                    .text_size(px(theme::SMALL))
                    .text_color(theme::body())
                    .child(select::text(diff.message.trim().to_owned())),
            )
        })
        .child(small().child(select::text(format!("{} \u{b7} {when}", c.author))))
        .child(
            small()
                .font_family(theme::MONO)
                .child(select::text(c.commit.0.clone())),
        )
        .child(match c.parents.len() {
            0 => small().child("The first commit: it has no parent."),
            1 => small().child("Parent").children(parents),
            _ => small().child("Parents").children(parents),
        })
        .when(is_merge, |d| {
            d.child(small().child("A merge, shown against its first parent."))
        })
        .when(diff.total.files == 0, |d| {
            d.child(small().child("This commit changes no files."))
        })
        .into_any_element()
}

fn changed_row(i: usize, c: &Changed, cx: &mut Context<GitView>) -> AnyElement {
    let selector = format!("git-changed-{}", c.path);
    let path = c.path.clone();
    let row = widgets::tipped(
        widgets::clickable(("git-changed", i)),
        format!("Go to the changes in {}", c.path).into(),
    );
    widgets::reachable(row)
        .debug_selector(move || selector.clone())
        .w_full()
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(14.))
        .py(px(2.))
        .text_size(px(theme::SMALL))
        .on_click(cx.listener(move |this, _, _, cx| {
            if let Some(page) = &this.shown {
                page.reveal(&path);
                cx.notify();
            }
        }))
        .child(
            div()
                .min_w_0()
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .child(c.path.clone()),
        )
        .child(
            div()
                .flex_none()
                .text_size(px(theme::TINY))
                .text_color(theme::muted())
                .child(counts(c)),
        )
        .into_any_element()
}

fn diff_row(page: &Page, i: usize, row: Row, cx: &mut Context<GitView>) -> AnyElement {
    let (path, kind, old, new, text) = match row {
        Row::File {
            path,
            status,
            counts,
            note,
        } => return file_row(path, format!("{status} \u{b7} {counts}"), note),
        Row::Hunk { header } => return diff::hunk(header).into_any_element(),
        Row::Comment { .. } => return div().into_any_element(),
        Row::Line {
            path,
            kind,
            old,
            new,
            text,
        } => (path, kind, old, new, text),
    };
    let is_removed = kind == LineKind::Removed;
    let (name, at) = match kind {
        LineKind::Removed => ("git-removed", old),
        LineKind::Added | LineKind::Context => ("git-line", new),
    };
    let at = at.unwrap_or(0);
    let selector = format!("{name}-{path}-{at}");
    let key = (path, at, is_removed);
    let (pieces, hidden) = wrap(&text, page.columns, page.whole.contains(&key));
    let lines = diff::line(&selector, kind, old, new, pieces);
    let more = (hidden > 0).then(|| {
        let selector = format!("git-show-all-{}-{at}", key.0);
        let more = widgets::icon_button(
            ("git-show-all", i),
            format!("Show all: {hidden} more characters"),
            false,
        );
        div().pl(px(LINE_INSET - 14.)).child(
            widgets::reachable(more)
                .debug_selector(move || selector.clone())
                .size(px(20.))
                .on_click(cx.listener(move |this, _, _, cx| this.show_all(key.clone(), cx)))
                .child(drawn(MORE, 14.)),
        )
    });
    div()
        .debug_selector(move || selector.clone())
        .w_full()
        .flex()
        .flex_col()
        .px(px(14.))
        .bg(diff::tint(kind))
        .text_color(theme::body())
        .children(lines)
        .children(more)
        .into_any_element()
}

fn file_row(path: String, about: String, note: Option<String>) -> AnyElement {
    let selector = format!("git-file-{path}");
    div()
        .debug_selector(move || selector.clone())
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
                        .child(select::text(about)),
                ),
        )
        .children(note.map(|n| {
            div()
                .text_size(px(theme::TINY))
                .text_color(theme::dim())
                .child(select::text(n))
        }))
        .into_any_element()
}

impl Render for GitView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.takes_focus) {
            window.focus(&self.focus, cx);
        }
        let header = self.header(cx);
        let outcome = self.outcome_line(cx);
        let body = match self.shown {
            Some(_) => self.commit(window, cx),
            None => Some(self.history(cx)),
        };
        div()
            .debug_selector(|| "git-view".into())
            .size_full()
            .flex()
            .flex_col()
            .child(header)
            .children(outcome)
            .children(body)
    }
}
