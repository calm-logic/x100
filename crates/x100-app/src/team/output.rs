//! An agent's live work log: one continuous stream across its driver sessions, read the way a
//! chat is, with a color-coded `"New Driver: ..."` indicator where one session hands over to the
//! next.
//!
//! The agent's transcript is the backbone: it is followed from the start, and each driver's
//! `driver_changed` entry marks a new session. Each session is one item of a list that scrolls as
//! a whole: a headless driver's log, or a terminal driver's recorded screen attached to its
//! terminal chunks, each as tall as what it holds. Only the most recent sessions are put in at
//! first; scrolling up to the seam at the top puts the next older ones in above it without
//! moving what is on view. The list follows the newest output while it is scrolled to the
//! bottom, and a button brings it back there once it is not.

use std::collections::{HashMap, HashSet, VecDeque};

use gpui::{
    AnyElement, Context, Entity, FollowMode, FontWeight, ListAlignment, ListState, SharedString,
    StyleRefinement, Subscription, Task, Window, div, list, prelude::*,
};
use x100_client::chrome::Chrome;
use x100_client::{Change, ClientError};
use x100_core::driver::{Purpose, StartReason, View};
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, DriverId, ProjectId};
use x100_core::terminal::{Chunk, ChunkKind};
use x100_core::transcript::{Entry, Item};
use x100_proto::{ErrorCode, ResizeTerminal};

use super::log::{self, LogWriter};
use crate::session::{Session, SessionEvent};
use crate::term::{PaneCells, Sizing, TerminalView};
use crate::{select, theme, widgets};

/// Until a terminal's first chunk gives its size: the size the daemon starts terminals at.
const DEFAULT_SIZE: (usize, usize) = (100, 40);
/// Number of most-recent driver sessions put in the stream before scrolling up.
const INITIAL_SESSIONS: usize = 2;
/// Number of older driver sessions put in each time the top seam is scrolled to.
const OLDER_BATCH: usize = 2;
/// How far past the visible part the list lays out sessions, so a seam is ready before it shows.
const OVERDRAW: f32 = 600.;
/// Cap on buffered bytes for the latest thought shown in the collapsed terminal strip.
const MAX_THOUGHT_BYTES: usize = 2_000;

/// One recorded driver session in chronological order.
struct DriverSession {
    driver: DriverId,
    change: log::Change,
    view: View,
    chrome: Option<Chrome>,
    pack_bytes: Option<usize>,
    items: Vec<Item>,
}

/// One session in the stream: `sessions[loaded_from + i]` is `segments[i]`.
struct Segment {
    driver: DriverId,
    view: Entity<TerminalView>,
    /// Inline `"New Driver: ..."` indicator shown above a terminal screen segment.
    marker: Option<InlineMarker>,
    /// Writes this session's transcript into its log.
    writer: LogWriter,
    kind: Kind,
}

#[derive(Clone)]
struct InlineMarker {
    head: SharedString,
    effort: SharedString,
    reason: SharedString,
    plain: SharedString,
}

impl InlineMarker {
    fn from_change(change: &log::Change) -> Self {
        let (head, effort, reason) = change.inline_parts();
        Self {
            head: head.into(),
            effort: effort.into(),
            reason: reason.into(),
            plain: change.inline_text().into(),
        }
    }
}

enum Kind {
    /// A headless driver's log, written from its transcript.
    Log,
    /// A terminal driver's recorded screen, attached while it is in the stream.
    Screen {
        state: Screen,
        _follow: Task<()>,
        _pane: Subscription,
    },
}

enum Screen {
    Opening(Vec<Item>),
    Following,
    Transcript,
}

/// What the state says about a change of driver.
enum Read {
    Pending,
    NotTheAgents,
    Change(log::Change, View, Option<Chrome>),
}

/// A segment as tests see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentShown {
    pub terminal_of: Option<DriverId>,
    pub marker: Option<String>,
    pub text: String,
    pub screen: Vec<String>,
    /// The rows the pane draws: the screen without its program's box.
    pub painted: Vec<String>,
}

pub struct AgentOutput {
    session: Entity<Session>,
    project: ProjectId,
    agent: AgentId,
    /// Every work driver session seen in the transcript, oldest first.
    sessions: Vec<DriverSession>,
    /// Index of the oldest session in the stream.
    loaded_from: usize,
    /// True once older sessions were scrolled to, so new sessions are added without taking the
    /// oldest out.
    expanded_older: bool,
    /// The sessions `sessions[loaded_from..]`, one list item each.
    segments: Vec<Segment>,
    /// A line of the view's own, under the sessions, when the transcript cannot be followed.
    notice: Option<Entity<TerminalView>>,
    /// Entries not yet shown, in order: the first waits until the state can describe it.
    queue: VecDeque<Entry>,
    /// Each driver's start pack, by size, attached once its driver session begins.
    packs: HashMap<DriverId, usize>,
    /// Drivers whose entries are not shown: lab drivers.
    hidden: HashSet<DriverId>,
    /// The agent's most recent non-empty thought text, shown in the collapsed terminal strip.
    latest_thought: Option<String>,
    accumulating_thought: bool,
    list: ListState,
    renders: usize,
    _transcript: Task<()>,
    _subscription: Subscription,
}

impl AgentOutput {
    pub fn new(
        session: Entity<Session>,
        project: ProjectId,
        agent: AgentId,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.subscribe(&session, move |this, _, event, cx| match event {
            SessionEvent::Changed(Change::Project { project, .. }) if *project == this.project => {
                this.state_changed(cx)
            }
            SessionEvent::Changed(Change::Reset) => this.state_changed(cx),
            _ => {}
        });
        // Measured whole, sessions put in above included: unmeasured ones count as no height,
        // and a scroll up would stop at the top of the last one measured, short of the oldest.
        let list =
            ListState::new(0, ListAlignment::Bottom, crate::theme::px(OVERDRAW)).measure_all();
        list.set_follow_mode(FollowMode::Tail);
        // At the top seam the next older sessions go in above. Not from inside the handler: the
        // list is mid-scroll there, and putting items in would borrow it again.
        let this = cx.weak_entity();
        list.set_scroll_handler(move |event, _, cx| {
            if event.visible_range.start == 0 {
                let this = this.clone();
                cx.defer(move |cx| {
                    let _ = this.update(cx, |o, cx| o.load_older(cx));
                });
            }
        });
        let client = session.read(cx).client().clone();
        let transcript = cx.spawn(async move |this, cx| {
            let mut stream = match client.follow_transcript(project, agent, None).await {
                Ok(stream) => stream,
                Err(e) => {
                    let _ = this.update(cx, |o, cx| {
                        o.notice(&format!("The transcript could not be followed: {e}"), cx)
                    });
                    return;
                }
            };
            while let Some((_, entry)) = stream.next().await {
                if this.update(cx, |o, cx| o.entry(entry, cx)).is_err() {
                    return;
                }
            }
        });
        Self {
            session,
            project,
            agent,
            sessions: Vec::new(),
            loaded_from: 0,
            expanded_older: false,
            segments: Vec::new(),
            notice: None,
            queue: VecDeque::new(),
            packs: HashMap::new(),
            hidden: HashSet::new(),
            latest_thought: None,
            accumulating_thought: false,
            list,
            renders: 0,
            _transcript: transcript,
            _subscription: subscription,
        }
    }

    pub fn agent(&self) -> AgentId {
        self.agent
    }

    pub fn renders(&self) -> usize {
        self.renders
    }

    /// Total number of work driver sessions recorded for this agent.
    pub fn session_count(&self) -> usize {
        self.sessions.len()
    }

    /// Number of older driver sessions not in the stream yet, waiting at the top seam.
    pub fn hidden_older_count(&self) -> usize {
        self.loaded_from
    }

    /// Whether the stream follows the newest output: it is scrolled to the bottom.
    pub fn following(&self) -> bool {
        self.list.is_following_tail()
    }

    /// Puts the next older driver sessions in above the oldest one in the stream, keeping what
    /// is on view where it is. Returns `true` if any were put in.
    pub fn load_older(&mut self, cx: &mut Context<Self>) -> bool {
        if self.loaded_from == 0 {
            return false;
        }
        self.expanded_older = true;
        let from = self.loaded_from.saturating_sub(OLDER_BATCH);
        let older: Vec<Segment> = (from..self.loaded_from)
            .map(|i| self.segment(i, cx))
            .collect();
        let count = older.len();
        self.segments.splice(0..0, older);
        self.loaded_from = from;
        self.list.splice(0..0, count);
        self.list.remeasure_items(0..count);
        cx.notify();
        true
    }

    /// Scrolls to the newest output and follows it again.
    pub fn scroll_to_latest(&mut self, cx: &mut Context<Self>) {
        self.list.set_follow_mode(FollowMode::Tail);
        cx.notify();
    }

    /// The most recent non-empty line of text the agent thought, for the collapsed terminal strip.
    pub fn latest_thought(&self) -> Option<&str> {
        let text = self.latest_thought.as_deref()?;
        text.lines().rev().map(str::trim).find(|l| !l.is_empty())
    }

    fn record_thought(&mut self, item: &Item, cx: &mut Context<Self>) {
        match item {
            Item::TurnStarted | Item::ToolCall { .. } | Item::DriverChanged { .. } => {
                self.accumulating_thought = false;
            }
            Item::Text { text } => {
                if self.accumulating_thought {
                    if let Some(prev) = &mut self.latest_thought
                        && prev.len() < MAX_THOUGHT_BYTES
                    {
                        let left = MAX_THOUGHT_BYTES - prev.len();
                        if text.len() <= left {
                            prev.push_str(text);
                        } else {
                            let mut cut = left;
                            while cut > 0 && !text.is_char_boundary(cut) {
                                cut -= 1;
                            }
                            prev.push_str(&text[..cut]);
                        }
                        cx.notify();
                    }
                } else {
                    let trimmed = text.trim_start();
                    if !trimmed.is_empty() {
                        let mut buf = String::new();
                        let take = trimmed.len().min(MAX_THOUGHT_BYTES);
                        let mut cut = take;
                        while cut > 0 && !trimmed.is_char_boundary(cut) {
                            cut -= 1;
                        }
                        buf.push_str(&trimmed[..cut]);
                        self.latest_thought = Some(buf);
                        self.accumulating_thought = true;
                        cx.notify();
                    }
                }
            }
            _ => {}
        }
    }

    pub fn terminals(&self) -> Vec<Entity<TerminalView>> {
        self.segments
            .iter()
            .map(|s| s.view.clone())
            .chain(self.notice.clone())
            .collect()
    }

    pub fn shown(&self, cx: &gpui::App) -> Vec<SegmentShown> {
        let shown = |view: &Entity<TerminalView>, terminal_of, marker| {
            let view = view.read(cx);
            let grid = view.grid();
            SegmentShown {
                terminal_of,
                marker,
                text: grid.all_text(),
                screen: grid.screen_text(),
                painted: view.shown_text(),
            }
        };
        self.segments
            .iter()
            .map(|s| {
                let terminal_of = match &s.kind {
                    Kind::Screen { .. } => Some(s.driver),
                    Kind::Log => None,
                };
                shown(
                    &s.view,
                    terminal_of,
                    s.marker.as_ref().map(|m| m.plain.to_string()),
                )
            })
            .chain(self.notice.iter().map(|v| shown(v, None, None)))
            .collect()
    }

    fn state_changed(&mut self, cx: &mut Context<Self>) {
        self.pump(cx);
    }

    fn entry(&mut self, entry: Entry, cx: &mut Context<Self>) {
        self.queue.push_back(entry);
        self.pump(cx);
    }

    /// Shows queued entries in order, stopping at a change of driver the state cannot describe
    /// yet. The next change of state tries again.
    fn pump(&mut self, cx: &mut Context<Self>) {
        while let Some(entry) = self.queue.front() {
            let driver = entry.driver;
            match &entry.item {
                Item::StartPack { text } => {
                    self.packs.insert(driver, text.len());
                }
                Item::DriverChanged { from } => match self.read_change(driver, *from, cx) {
                    Read::Pending => return,
                    Read::NotTheAgents => {
                        self.packs.remove(&driver);
                        self.hidden.insert(driver);
                    }
                    Read::Change(change, view, chrome) => {
                        self.accumulating_thought = false;
                        self.begin(driver, change, view, chrome, cx);
                    }
                },
                _ if self.hidden.contains(&driver) => {}
                item => {
                    let item = item.clone();
                    self.record_thought(&item, cx);
                    self.show(driver, item, cx);
                }
            }
            self.queue.pop_front();
        }
    }

    fn state<R>(&self, cx: &Context<Self>, f: impl FnOnce(&ProjectState) -> R) -> Option<R> {
        self.session.read(cx).project(self.project, |p, _| f(p))
    }

    /// The change to `driver`, once the state has its record.
    fn read_change(&self, driver: DriverId, from: Option<DriverId>, cx: &Context<Self>) -> Read {
        let agent = self.agent;
        self.session
            .read(cx)
            .project(self.project, |p, daemon| {
                let Some(record) = p.driver(driver) else {
                    return Read::Pending;
                };
                if record.driver.purpose != Purpose::Work {
                    return Read::NotTheAgents;
                }
                let number = |d: DriverId| {
                    p.agent(agent)?
                        .drivers
                        .iter()
                        .filter(|id| {
                            p.driver(**id)
                                .is_some_and(|r| r.driver.purpose == Purpose::Work)
                        })
                        .position(|id| *id == d)
                        .map(|i| i + 1)
                };
                let previous = from.and_then(|old| {
                    let state = p.driver(old).map(|r| &r.state);
                    let why = match (state.and_then(log::ended), &record.driver.why) {
                        (Some(ended), _) => ended,
                        (None, StartReason::Handoff(h)) => log::handoff_cause(&h.cause),
                        (None, _) => "it had not stopped yet".into(),
                    };
                    Some((number(old)?, why))
                });
                let change = log::Change {
                    number: number(driver).unwrap_or(1),
                    label: log::driver_label(daemon, &record.driver),
                    started_for: log::started_for(p, &record.driver.why),
                    previous,
                };
                let chrome = daemon
                    .harness(record.driver.harness)
                    .and_then(|h| Chrome::of(&h.kind));
                Read::Change(change, record.driver.view, chrome)
            })
            .unwrap_or(Read::Pending)
    }

    fn begin(
        &mut self,
        driver: DriverId,
        change: log::Change,
        view: View,
        chrome: Option<Chrome>,
        cx: &mut Context<Self>,
    ) {
        let pack_bytes = self.packs.remove(&driver);
        self.sessions.push(DriverSession {
            driver,
            change,
            view,
            chrome,
            pack_bytes,
            items: Vec::new(),
        });
        let segment = self.segment(self.sessions.len() - 1, cx);
        let at = self.segments.len();
        self.segments.push(segment);
        self.list.splice(at..at, 1);
        // Until older sessions are scrolled to, only the most recent stay in the stream: the
        // rest wait at the top seam.
        if !self.expanded_older && self.segments.len() > INITIAL_SESSIONS {
            let out = self.segments.len() - INITIAL_SESSIONS;
            self.segments.drain(..out);
            self.loaded_from += out;
            self.list.splice(0..out, 0);
        }
        cx.notify();
    }

    /// The stream's item for `sessions[index]`, with what it recorded so far.
    fn segment(&mut self, index: usize, cx: &mut Context<Self>) -> Segment {
        let session = &self.sessions[index];
        let driver = session.driver;
        let mut writer = LogWriter::default();
        match session.view {
            View::Headless => {
                let mut text = session.change.inline_ansi();
                if let Some(n) = session.pack_bytes {
                    text.push_str(&log::notice(&format!(
                        "  started from a start pack of {}",
                        words(n)
                    )));
                }
                for item in &session.items {
                    text.push_str(&writer.item(item));
                }
                let view = log_view(cx);
                view.update(cx, |v, cx| v.feed(text.as_bytes(), cx));
                Segment {
                    driver,
                    view,
                    marker: None,
                    writer,
                    kind: Kind::Log,
                }
            }
            View::Terminal => {
                let (cols, rows) = DEFAULT_SIZE;
                let chrome = session.chrome;
                let marker = InlineMarker::from_change(&session.change);
                let held = session.items.clone();
                let view = cx.new(|cx| TerminalView::new(Sizing::Recorded(chrome), cols, rows, cx));
                let follow = self.follow(driver, cx);
                let pane = cx.subscribe(&view, move |this, _, cells: &PaneCells, cx| {
                    this.pane(driver, *cells, cx)
                });
                Segment {
                    driver,
                    view,
                    marker: Some(marker),
                    writer,
                    kind: Kind::Screen {
                        state: Screen::Opening(held),
                        _follow: follow,
                        _pane: pane,
                    },
                }
            }
        }
    }

    /// Records and shows one transcript item of `driver`'s.
    fn show(&mut self, driver: DriverId, item: Item, cx: &mut Context<Self>) {
        if let Some(session) = self.sessions.iter_mut().rev().find(|s| s.driver == driver) {
            session.items.push(item.clone());
        }
        // A session waiting at the top seam is written when it is put in, from what it recorded.
        let Some(segment) = self.segments.iter_mut().rev().find(|s| s.driver == driver) else {
            return;
        };
        let text = match &mut segment.kind {
            Kind::Screen {
                state: Screen::Opening(held),
                ..
            } => {
                held.push(item);
                return;
            }
            Kind::Screen {
                state: Screen::Following,
                ..
            } => return,
            Kind::Log
            | Kind::Screen {
                state: Screen::Transcript,
                ..
            } => segment.writer.item(&item),
        };
        segment.view.update(cx, |v, cx| v.feed(text.as_bytes(), cx));
    }

    fn follow(&self, driver: DriverId, cx: &mut Context<Self>) -> Task<()> {
        let client = self.session.read(cx).client().clone();
        let project = self.project;
        cx.spawn(async move |this, cx| {
            let mut stream = match client.follow_terminal(project, driver, None).await {
                Ok(stream) => stream,
                Err(e) => {
                    let _ = this.update(cx, |o, cx| o.refused(driver, e, cx));
                    return;
                }
            };
            if this.update(cx, |o, _| o.opened(driver)).is_err() {
                return;
            }
            while let Some((_, chunk)) = stream.next().await {
                if this.update(cx, |o, cx| o.chunk(driver, chunk, cx)).is_err() {
                    return;
                }
            }
        })
    }

    /// A screen's pane settled at a new size: a live driver's program is asked to draw at it. One
    /// that has ended is left at the size it last drew at.
    fn pane(&mut self, driver: DriverId, cells: PaneCells, cx: &mut Context<Self>) {
        let live = self
            .state(cx, |p| p.driver(driver).is_some_and(|d| d.state.is_live()))
            .unwrap_or(false);
        if !live {
            return;
        }
        let (min, max) = (ResizeTerminal::MIN, ResizeTerminal::MAX);
        let cols = cells.cols.clamp(min.0, max.0);
        let rows = cells.rows.clamp(min.1, max.1);
        let client = self.session.read(cx).client().clone();
        let project = self.project;
        cx.background_spawn(async move {
            let _ = client.resize_terminal(project, driver, cols, rows).await;
        })
        .detach();
    }

    fn screen_mut(&mut self, driver: DriverId) -> Option<(&Entity<TerminalView>, &mut Screen)> {
        self.segments.iter_mut().find_map(|s| match &mut s.kind {
            Kind::Screen { state, .. } if s.driver == driver => Some((&s.view, state)),
            _ => None,
        })
    }

    fn opened(&mut self, driver: DriverId) {
        if let Some((_, state)) = self.screen_mut(driver) {
            *state = Screen::Following;
        }
    }

    fn chunk(&mut self, driver: DriverId, chunk: Chunk, cx: &mut Context<Self>) {
        let Some((view, _)) = self.screen_mut(driver) else {
            return;
        };
        view.update(cx, |v, cx| match chunk.what {
            ChunkKind::Resize { cols, rows } => v.resize(cols.into(), rows.into(), cx),
            ChunkKind::Output { bytes } => v.feed(&bytes.0, cx),
        });
    }

    /// The daemon will not show this driver's terminal: say so in a plain line, and show its
    /// transcript in its place.
    fn refused(&mut self, driver: DriverId, error: ClientError, cx: &mut Context<Self>) {
        let line = match &error {
            ClientError::Rpc(e) if e.code == ErrorCode::NotFound => {
                "This driver has no terminal to show. Its transcript follows.".into()
            }
            e => format!("The terminal could not be followed ({e}). The transcript follows."),
        };
        let log = log_view(cx);
        let Some(segment) = self
            .segments
            .iter_mut()
            .find(|s| s.driver == driver && matches!(s.kind, Kind::Screen { .. }))
        else {
            return;
        };
        let Kind::Screen { state, .. } = &mut segment.kind else {
            return;
        };
        let held = match std::mem::replace(state, Screen::Transcript) {
            Screen::Opening(held) => held,
            Screen::Following | Screen::Transcript => Vec::new(),
        };
        let mut text = log::notice(&line);
        for item in &held {
            text.push_str(&segment.writer.item(item));
        }
        log.update(cx, |v, cx| v.feed(text.as_bytes(), cx));
        segment.view = log;
        cx.notify();
    }

    /// A line of the view's own, when there is nothing else to show.
    fn notice(&mut self, text: &str, cx: &mut Context<Self>) {
        let line = log::notice(text);
        let view = self.notice.get_or_insert_with(|| log_view(cx)).clone();
        view.update(cx, |v, cx| v.feed(line.as_bytes(), cx));
        cx.notify();
    }

    /// One session of the stream, with its driver's marker above a terminal screen.
    fn item(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(s) = self.segments.get(i) else {
            return div().into_any_element();
        };
        let (view, marker) = (s.view.clone(), s.marker.clone());
        let height = view.update(cx, |v, _| v.height(window));
        div()
            .w_full()
            .flex()
            .flex_col()
            .children(marker.map(|m| inline_driver_banner(i, &m)))
            .child(
                div()
                    .w_full()
                    .h(height)
                    .debug_selector(move || format!("segment-{i}"))
                    .child(view.cached(StyleRefinement::default().w_full().h(height))),
            )
            .into_any_element()
    }
}

/// Color-coded inline `"New Driver: ..."` indicator rendered seamlessly between stitched sessions.
fn inline_driver_banner(i: usize, m: &InlineMarker) -> AnyElement {
    let effort_colour = match m.effort.as_ref() {
        "max" => theme::error(),
        "high" => gpui::rgb(0xb79df5),
        "medium" => theme::link(),
        _ => theme::live(),
    };
    div()
        .debug_selector(move || format!("driver-marker-{i}"))
        .flex_none()
        .w_full()
        .flex()
        .items_center()
        .gap(crate::theme::px(8.))
        .px(crate::theme::px(10.))
        .py(crate::theme::px(6.))
        .font_family(theme::MONO)
        .text_size(crate::theme::px(theme::TINY))
        .child(
            div()
                .flex_none()
                .w(crate::theme::px(14.))
                .h(crate::theme::px(1.))
                .bg(gpui::rgba(0x38bdf866)),
        )
        .child(
            div()
                .flex_none()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(gpui::rgb(0x38bdf8))
                .child(select::label("New Driver:")),
        )
        .child(
            div()
                .flex_none()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::text())
                .child(select::label(m.head.clone())),
        )
        .when(!m.effort.is_empty(), |d| {
            d.child(
                div()
                    .flex_none()
                    .px(crate::theme::px(5.))
                    .py(crate::theme::px(1.))
                    .rounded(crate::theme::px(4.))
                    .bg(theme::raised())
                    .text_color(effort_colour)
                    .child(select::label(m.effort.clone())),
            )
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .text_color(theme::muted())
                .child(select::label(format!("- {}", m.reason))),
        )
        .child(
            div()
                .flex_1()
                .min_w(crate::theme::px(12.))
                .h(crate::theme::px(1.))
                .bg(gpui::rgba(0x38bdf844)),
        )
        .into_any_element()
}

/// A terminal for a log the app writes. It has no cursor: nothing is typed there.
fn log_view<T>(cx: &mut Context<T>) -> Entity<TerminalView> {
    let (cols, rows) = DEFAULT_SIZE;
    cx.new(|cx| {
        let mut view = TerminalView::new(Sizing::Fit, cols, rows, cx);
        view.feed(b"\x1b[?25l", cx);
        view
    })
}

/// A start pack's size in words a builder reads: "4 KB".
fn words(bytes: usize) -> String {
    crate::words::size(bytes as u64)
}

impl Render for AgentOutput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        let notice = self.notice.clone().map(|view| {
            let height = view.update(cx, |v, _| v.height(window));
            div()
                .flex_none()
                .w_full()
                .h(height)
                .child(view.cached(StyleRefinement::default().w_full().h(height)))
        });
        let behind = !self.segments.is_empty() && !self.list.is_following_tail();
        div()
            .relative()
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(gpui::rgb(crate::term::BACKGROUND))
            .overflow_hidden()
            .child(
                div()
                    .debug_selector(|| "agent-output".into())
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(list(self.list.clone(), cx.processor(Self::item)).size_full()),
            )
            .children(notice)
            .when(self.segments.is_empty() && self.notice.is_none(), |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .p(crate::theme::px(14.))
                        .font_family(theme::MONO)
                        .text_size(crate::theme::px(theme::SMALL))
                        .text_color(theme::dim())
                        .child("No driver has worked for this agent yet."),
                )
            })
            // Scrolled up, the way back to the newest output.
            .when(behind, |d| {
                d.child(
                    div()
                        .absolute()
                        .bottom(crate::theme::px(12.))
                        .right(crate::theme::px(16.))
                        .child(
                            widgets::round_button("latest-output", "\u{2193}")
                                .debug_selector(|| "latest-output".into())
                                .bg(theme::raised())
                                .on_click(cx.listener(|this, _, _, cx| this.scroll_to_latest(cx))),
                        ),
                )
            })
    }
}
