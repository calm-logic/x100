//! The Log tab: every action by every agent, newest first, one line each.
//!
//! It reads the project's log from the daemon a page at a time with `events.read`, newest first,
//! and follows it by reading what came after the newest event it holds whenever the client's state
//! says there is more. Lines are made once, as the events arrive, and only the rows in view are
//! laid out, so a log of tens of thousands of events costs what a screenful does. Runs of routine
//! egress show as one line each, folded by `x100_client::loglines`, which the terminal shares.

use x100_client::wording;

use std::collections::HashMap;

use gpui::{
    Context, Entity, ScrollStrategy, Subscription, UniformListScrollHandle, Window, div,
    prelude::*, px, uniform_list,
};
use x100_client::Change;
use x100_client::loglines::{LogLines, Row, View};
use x100_core::appearance::Appearance;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::ProjectPart;
use x100_core::id::{AgentId, FileId, ProjectId};

pub use wording::{Names, kind, line, request, request_details};

use crate::face;
use crate::notice::{self, Outcome};
use crate::select;
use crate::session::{Session, SessionEvent};
use crate::theme;

pub const ROW_HEIGHT: f32 = 36.;
/// Events in the page read when the tab opens and when the list is scrolled near its end.
/// Maximum number of events fetched in one Log tab request.
pub const PAGE: u32 = 200;
/// Events read at a time when catching up with new ones.
const CATCH_UP: u32 = 500;
/// How close to the end of what is loaded the list may scroll before it reads an older page.
const LOOK_AHEAD: usize = 40;

pub struct LogView {
    session: Entity<Session>,
    project: ProjectId,
    lines: LogLines,
    audit: bool,
    housekeeping: bool,
    newest: Option<Seq>,
    oldest: Option<Seq>,
    /// There are events older than the oldest loaded.
    older: bool,
    loading: bool,
    /// The list was scrolled near its end while a read was going.
    wants_older: bool,
    /// Names of files from the events that added them, for those the session never saw.
    files: HashMap<FileId, String>,
    scroll: UniformListScrollHandle,
    /// How many rows the last draw laid out, to show that the rest are not.
    drawn: usize,
    error: Option<Outcome>,
    _subscription: Subscription,
}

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

    /// The lines loaded, newest first.
    pub fn lines(&self) -> &LogLines {
        &self.lines
    }

    /// Every raw event, when the audit selector is on.
    pub fn audit(&self) -> bool {
        self.audit
    }

    pub fn set_audit(&mut self, audit: bool, cx: &mut Context<Self>) {
        self.audit = audit;
        self.fill_empty(cx);
        self.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        cx.notify();
    }

    /// An entirely hidden page must not strand older meaningful outcomes.
    fn fill_empty(&mut self, cx: &mut Context<Self>) {
        if self.lines.view_len(self.mode()) == 0 && self.older {
            self.wants_older = true;
            self.sync(cx);
        }
    }

    /// Selected rows, newest first, while retaining the full loaded audit.
    pub fn visible(&self) -> Vec<&Row> {
        self.lines.view(self.mode())
    }

    fn mode(&self) -> View {
        selected_mode(self.audit, self.housekeeping)
    }

    pub fn drawn(&self) -> usize {
        self.drawn
    }

    /// Whether every event up to the client's newest is loaded and nothing is being read.
    pub fn caught_up(&self, cx: &gpui::App) -> bool {
        let seq = self
            .session
            .read(cx)
            .project(self.project, |p, _| p.seq())
            .flatten();
        !self.loading && self.newest == seq
    }

    fn looks(&self, cx: &gpui::App) -> HashMap<AgentId, Appearance> {
        self.session
            .read(cx)
            .project(self.project, |p, _| {
                p.agents().map(|a| (a.id, a.appearance)).collect()
            })
            .unwrap_or_default()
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

    /// Reads whatever is missing: the first page, what came after the newest line, or an older
    /// page, one read at a time.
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
                        // An empty read cannot be asked again to any more effect.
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

    /// Takes a page in, and says whether it held anything. `forward` pages are oldest first and
    /// newer than everything held; the others are newest first and older.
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
        // Oldest first from here, so an added file is known by the time its removal is read.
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
            // A reader scrolled down keeps their place while new lines arrive above. Folding can
            // also take lines away above them, when a request joins a run, so the place moves by
            // the change in the count either way.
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

fn row(l: &Row, look: Option<Appearance>) -> gpui::Div {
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
        .child(look.map_or_else(|| face::blank(18.), |l| face::face(18., l)))
        .child(
            div()
                .flex_none()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(theme::text())
                .child(select::text(l.who.clone())),
        )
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
                    // Looked up as drawn, so a changed look shows on rows made before it.
                    let looks = this.looks(cx);
                    let mode = this.mode();
                    range
                        .filter_map(|i| {
                            let l = this.lines.view_get(mode, i)?;
                            Some(row(l, l.by.and_then(|a| looks.get(&a).copied())))
                        })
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
                crate::widgets::clickable("log-housekeeping")
                    .debug_selector(|| "log-housekeeping".into())
                    .px(px(16.))
                    .py(px(8.))
                    .child(if self.housekeeping {
                        "Hide housekeeping"
                    } else {
                        "Show housekeeping"
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.housekeeping = !this.housekeeping;
                        this.fill_empty(cx);
                        cx.notify();
                    })),
            )
            .child(
                crate::widgets::clickable("log-audit")
                    .debug_selector(|| "log-audit".into())
                    .px(px(16.))
                    .py(px(8.))
                    .child(if self.audit {
                        "Audit: every event · Show compact outcomes"
                    } else {
                        "Compact outcomes · Show audit"
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.set_audit(!this.audit, cx))),
            )
            .child(div().flex_1().min_h_0().child(body))
    }
}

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
