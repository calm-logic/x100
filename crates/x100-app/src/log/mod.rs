use x100_client::wording;

use std::collections::HashMap;

use crate::zoom::px;
use gpui::{
    Context, Entity, EventEmitter, FontWeight, ScrollStrategy, SharedString, Stateful,
    Subscription, UniformListScrollHandle, Window, div, prelude::*, uniform_list,
};
use x100_client::Change;
use x100_client::loglines::{About, LogLines, Row, View};
use x100_client::roadmap;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::{ProjectPart, ProjectState};
use x100_core::id::{FileId, ProjectId, TaskId};
use x100_core::thread::ThreadKey;

pub use wording::{Names, kind, line, request, request_details};

use crate::chat::icons::drawn;
use crate::notice::{self, Outcome};
use crate::select;
use crate::session::{Session, SessionEvent};
use crate::tabs::Open;
use crate::{theme, widgets};

pub const ROW_HEIGHT: f32 = 36.;
pub const PAGE: u32 = 200;
const CATCH_UP: u32 = 500;
const LOOK_AHEAD: usize = 40;

pub struct LogView {
    session: Entity<Session>,
    project: ProjectId,
    lines: LogLines,
    audit: bool,
    housekeeping: bool,
    newest: Option<Seq>,
    oldest: Option<Seq>,
    older: bool,
    loading: bool,
    wants_older: bool,
    files: HashMap<FileId, String>,
    scroll: UniformListScrollHandle,
    drawn: usize,
    error: Option<Outcome>,
    _subscription: Subscription,
}

impl EventEmitter<Open> for LogView {}

impl LogView {
    pub fn new(session: Entity<Session>, project: ProjectId, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| {
            if let SessionEvent::Changed(change) = event {
                this.changed(change, cx);
            }
        });
        let mut view = Self {
            session,
            project,
            lines: LogLines::default(),
            audit: false,
            housekeeping: false,
            newest: None,
            oldest: None,
            older: false,
            loading: false,
            wants_older: false,
            files: HashMap::new(),
            scroll: UniformListScrollHandle::new(),
            drawn: 0,
            error: None,
            _subscription: subscription,
        };
        view.sync(cx);
        view
    }

    pub fn lines(&self) -> &LogLines {
        &self.lines
    }

    pub fn audit(&self) -> bool {
        self.audit
    }

    pub fn set_audit(&mut self, audit: bool, cx: &mut Context<Self>) {
        self.audit = audit;
        self.fill_empty(cx);
        self.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn fill_empty(&mut self, cx: &mut Context<Self>) {
        if self.lines.view_len(self.mode()) == 0 && self.older {
            self.wants_older = true;
            self.sync(cx);
        }
    }

    pub fn visible(&self) -> Vec<&Row> {
        self.lines.view(self.mode())
    }

    fn mode(&self) -> View {
        selected_mode(self.audit, self.housekeeping)
    }

    pub fn drawn(&self) -> usize {
        self.drawn
    }

    pub fn caught_up(&self, cx: &gpui::App) -> bool {
        let seq = self
            .session
            .read(cx)
            .project(self.project, |p, _| p.seq())
            .flatten();
        !self.loading && self.newest == seq
    }

    fn changed(&mut self, change: &Change, cx: &mut Context<Self>) {
        match change {
            Change::Project { project, changes }
                if *project == self.project && changes.parts.contains(&ProjectPart::Looks) =>
            {
                self.sync(cx);
                cx.notify();
            }
            Change::Project { project, changes }
                if *project == self.project && changes.parts.contains(&ProjectPart::Log) =>
            {
                self.sync(cx);
            }
            Change::Reset => {
                self.lines = LogLines::default();
                self.newest = None;
                self.oldest = None;
                self.sync(cx);
            }
            _ => {}
        }
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        let session = self.session.read(cx);
        let client = session.client().clone();
        let project = self.project;
        let held = session.project(project, |p, _| p.seq()).flatten();
        let (newest, oldest) = (self.newest, self.oldest);
        enum Read {
            First,
            After(Seq),
            Before(Seq),
        }
        let read = match (newest, oldest) {
            (None, _) if held.is_some() => Read::First,
            (Some(n), _) if held > Some(n) => Read::After(n),
            (_, Some(o)) if self.older && self.wants_older => Read::Before(o),
            _ => return,
        };
        self.loading = true;
        let request = async move {
            match read {
                Read::First => (
                    false,
                    client.read_events_before(project, None, PAGE).await,
                    PAGE,
                ),
                Read::After(n) => (
                    true,
                    client.read_events_after(project, Some(n), CATCH_UP).await,
                    CATCH_UP,
                ),
                Read::Before(o) => (
                    false,
                    client.read_events_before(project, Some(o), PAGE).await,
                    PAGE,
                ),
            }
        };
        cx.spawn(async move |this, cx| {
            let (forward, result, limit) = request.await;
            let _ = this.update(cx, |view, cx| {
                view.loading = false;
                match result {
                    Ok(events) => {
                        view.error = None;
                        if view.ingest(events, forward, limit, cx) {
                            view.fill_empty(cx);
                            view.sync(cx);
                        }
                    }
                    Err(e) => view.error = Some(Outcome::of(&e)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn ingest(
        &mut self,
        mut events: Vec<Envelope<ProjectEvent>>,
        forward: bool,
        limit: u32,
        cx: &mut Context<Self>,
    ) -> bool {
        if !forward {
            events.reverse();
            self.older =
                events.len() as u32 == limit && events.first().is_some_and(|e| e.seq > Seq(1));
        }
        x100_client::loglines::learn_file_names(&events, &mut self.files);
        let (Some(first), Some(last)) =
            (events.first().map(|e| e.seq), events.last().map(|e| e.seq))
        else {
            return false;
        };
        let session = self.session.read(cx);
        let mut files = session.file_names().clone();
        files.extend(self.files.iter().map(|(k, v)| (*k, v.clone())));
        let before = self.lines.view_len(self.mode());
        let lines = &mut self.lines;
        session.project(self.project, |p, daemon| {
            let names = Names {
                project: p,
                daemon,
                files: &files,
            };
            if forward {
                lines.add_newer(&events, &names);
            } else {
                lines.add_older(&events, &names);
            }
        });
        if forward {
            self.newest = Some(last);
            self.oldest.get_or_insert(first);
            let after = self.lines.view_len(self.mode());
            let top = self.scroll.0.borrow().base_handle.logical_scroll_top().0;
            if top > 0 && after != before {
                self.scroll.scroll_to_item_strict(
                    (top + after).saturating_sub(before),
                    ScrollStrategy::Top,
                );
            }
        } else {
            self.oldest = Some(first);
            self.newest.get_or_insert(last);
            self.wants_older = false;
        }
        true
    }
}

fn link(id: String, name: String, to: Open, cx: &Context<LogView>) -> Stateful<gpui::Div> {
    let drawn = id.clone();
    widgets::clickable(SharedString::from(id))
        .debug_selector(move || drawn.clone())
        .flex_none()
        .text_color(theme::link())
        .child(select::label(name))
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(to.clone())))
}

fn subject(
    p: &ProjectState,
    numbers: &HashMap<TaskId, usize>,
    about: About,
) -> Option<(String, Open)> {
    Some(match about {
        About::Task(task) => (
            roadmap::task_code(*numbers.get(&task)?),
            Open::Task(task),
        ),
        About::File(file) => (p.file(file)?.file.name.clone(), Open::Discussion(file)),
        About::Run(agent, run) => ("run".into(), Open::Run(ThreadKey::run(agent, run))),
    })
}

fn row(l: &Row, about: Option<(String, Open)>, cx: &Context<LogView>) -> gpui::Div {
    let who = match l.by {
        Some(agent) => link(
            format!("log-who-{}", l.seq.0),
            l.who.clone(),
            Open::Agent(agent),
            cx,
        )
        .font_weight(FontWeight::SEMIBOLD)
        .into_any_element(),
        None => div()
            .flex_none()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme::text())
            .child(select::text(l.who.clone()))
            .into_any_element(),
    };
    div()
        .h(px(ROW_HEIGHT))
        .w_full()
        .flex()
        .items_center()
        .gap(px(12.))
        .px(px(16.))
        .text_size(px(theme::TEXT))
        .child(
            div()
                .flex_none()
                .w(px(104.))
                .font_family(theme::MONO)
                .text_size(px(theme::TINY))
                .text_color(theme::dim())
                .child(select::text(l.at.clone())),
        )
        .child(who)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .text_color(theme::muted())
                .child(select::text(l.text.clone())),
        )
        .children(about.map(|(name, to)| {
            link(format!("log-about-{}", l.seq.0), name, to, cx).text_size(px(theme::SMALL))
        }))
}

impl Render for LogView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.lines.view_len(self.mode());
        let body = if count == 0 {
            div()
                .p(px(24.))
                .text_size(px(theme::TEXT))
                .text_color(theme::dim())
                .child("Nothing has happened yet. Every action by every agent is listed here.")
                .into_any_element()
        } else {
            uniform_list(
                "log",
                count,
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    this.drawn = range.len();
                    if range.end + LOOK_AHEAD >= this.lines.view_len(this.mode()) && this.older {
                        this.wants_older = true;
                        this.sync(cx);
                    }
                    let mode = this.mode();
                    let rows: Vec<&Row> = range
                        .filter_map(|i| this.lines.view_get(mode, i))
                        .collect();
                    let subjects = this.session.read(cx).project(this.project, |p, _| {
                        let numbers = roadmap::task_numbers(p);
                        rows.iter()
                            .map(|l| subject(p, &numbers, l.about?))
                            .collect::<Vec<_>>()
                    });
                    rows.into_iter()
                        .zip(subjects.unwrap_or_default())
                        .map(|(l, about)| row(l, about, cx))
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.scroll)
            .size_full()
            .into_any_element()
        };
        div()
            .id("log")
            .size_full()
            .flex()
            .flex_col()
            .when_some(self.error.as_ref(), |d, e| {
                d.child(div().px(px(16.)).py(px(8.)).child(notice::line(e)))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .px(px(12.))
                    .py(px(6.))
                    .child(
                        crate::widgets::icon_button(
                            "log-housekeeping",
                            if self.housekeeping {
                                "Hide housekeeping"
                            } else {
                                "Show housekeeping"
                            },
                            self.housekeeping,
                        )
                        .debug_selector(|| "log-housekeeping".into())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.housekeeping = !this.housekeeping;
                            this.fill_empty(cx);
                            cx.notify();
                        }))
                        .child(drawn(EYE, 15.)),
                    )
                    .child(
                        crate::widgets::icon_button(
                            "log-audit",
                            if self.audit {
                                "Audit: every event · Show compact outcomes"
                            } else {
                                "Compact outcomes · Show audit"
                            },
                            self.audit,
                        )
                        .debug_selector(|| "log-audit".into())
                        .on_click(cx.listener(|this, _, _, cx| this.set_audit(!this.audit, cx)))
                        .child(drawn(LIST, 15.)),
                    ),
            )
            .child(div().flex_1().min_h_0().child(body))
    }
}

const EYE: &str = r#"<path d="M2.5 12s3.5-6.5 9.5-6.5 9.5 6.5 9.5 6.5-3.5 6.5-9.5 6.5S2.5 12 2.5 12z"/><circle cx="12" cy="12" r="2.8"/>"#;
const LIST: &str = r#"<path d="M9 6.5h11M9 12h11M9 17.5h11M4.5 6.5h.01M4.5 12h.01M4.5 17.5h.01"/>"#;

fn selected_mode(audit: bool, housekeeping: bool) -> View {
    if audit {
        View::Audit
    } else if housekeeping {
        View::Housekeeping
    } else {
        View::Compact
    }
}

#[cfg(test)]
mod parity_tests {
    use super::outcomes;
    use super::*;

    #[test]
    fn compact_and_audit_keep_the_mixed_outcomes() {
        let (events, p, start) = outcomes::fixture();
        let d = x100_core::fold::DaemonState::default();
        let files = HashMap::new();
        let mut lines = LogLines::default();
        lines.add_newer(
            &events[start..],
            &Names {
                project: &p,
                daemon: &d,
                files: &files,
            },
        );
        let compact = lines.view(selected_mode(false, false));
        assert_eq!(compact.len(), 19);
        assert_eq!(lines.view(selected_mode(true, false)).len(), 32);
        assert_eq!(compact.last().unwrap().seq.0, start as u64 + 1);
        assert_eq!(compact.last().unwrap().through.0, start as u64 + 8);
        let text = compact
            .iter()
            .map(|r| r.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        for word in ["medium", "high", "held", "denied", "parity failure"] {
            assert!(text.to_lowercase().contains(word), "{word}: {text}");
        }
    }
}

#[cfg(test)]
#[path = "../../../x100-client/tests/common/outcomes.rs"]
mod outcomes;
