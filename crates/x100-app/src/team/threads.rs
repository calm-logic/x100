//! An agent's work as a thread: what its driver was given, said and thought, each call with its
//! result, the subagents it started, and what x100 did about its actions, in the order they
//! happened.
//!
//! **Decided by the owner, 2026-12-03:** threads, in the manner of T3 Code, rather than a
//! terminal, for agents and subagents. The assistant's words are plain blocks. The work between
//! them folds into one summary row, collapsed until opened, with a row for each call that opens
//! to its input and output. Thinking is a row of its own. A subagent is a card that opens its own
//! thread, with a way back to the thread that started it. The foot says what the thread waits on.
//!
//! The pane shows one thread at a time: the agent's current run, any other run it is in (an agent
//! may serve two tasks at once, each in a driver of its own), an earlier one, or a subagent's
//! under one of them. The raw terminal of a terminal driver is behind a toggle: a prompt that no
//! row of the session holds is there and nowhere else.

use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{
    AnyElement, Context, Entity, FollowMode, FontWeight, ListAlignment, ListState, SharedString,
    StyleRefinement, Subscription, Task, Window, div, list, prelude::*, px,
};
use x100_client::Change;
use x100_client::chrome::Chrome;
use x100_client::thread_view::{
    self as tv, Item, Separator, Shown, SubState, call_input, call_line, call_output, first_line,
};
use x100_core::fold::ProjectPart;
use x100_core::id::{AgentId, ProjectId};
use x100_core::thread::{Cursor, Row, RowItem, ThreadInfo, ThreadKey, View};
use x100_core::time::Timestamp;
use x100_core::transcript::Item as Entry;
use x100_proto::ListThreads;

use super::raw::{self, Raw, RawShown, RawState};
use crate::markdown::Markdown;
use crate::session::{Session, SessionEvent};
use crate::term::{Sizing, TerminalView};
use crate::{select, theme, widgets};

/// How far past the visible part the list lays out items, so the next ones are ready.
const OVERDRAW: f32 = 600.;
/// How much of a call's input or output a row opens to.
const OPEN_CHARS: usize = 6_000;

/// The thread being shown, and what has arrived of it.
struct Loaded {
    key: ThreadKey,
    view: View,
    items: Vec<Shown>,
    dirty: bool,
    _follow: Task<()>,
}

/// An item as it was last laid out: when it or what is open in it changes, it is laid out again.
#[derive(PartialEq)]
struct Drawn {
    shown: Shown,
    open: Vec<String>,
}

/// What the thread shows, as tests read it: one line per item, and what an opened row holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemShown {
    pub kind: &'static str,
    pub text: String,
    /// What is under a row opened: a summary row's calls, a call's input and output.
    pub open: Vec<String>,
}

pub struct ThreadPane {
    session: Entity<Session>,
    project: ProjectId,
    agent: AgentId,
    /// Every thread of the agent known, its subagents' too.
    infos: Vec<ThreadInfo>,
    /// The run picked, `None` while the pane follows the current one.
    run: Option<ThreadKey>,
    /// The subagents opened one under another, from the run: the last is the thread shown.
    path: Vec<ThreadKey>,
    earlier_open: bool,
    loaded: Option<Loaded>,
    expanded: HashSet<String>,
    drawn: Vec<Drawn>,
    markdown: HashMap<String, (usize, Markdown)>,
    list: ListState,
    raw_on: bool,
    raw: Option<Raw>,
    raw_scroll: gpui::ScrollHandle,
    /// A list of threads is being asked for, and whether another is wanted when it comes.
    listing: Option<bool>,
    renders: usize,
    _subscription: Subscription,
}

impl ThreadPane {
    pub fn new(
        session: Entity<Session>,
        project: ProjectId,
        agent: AgentId,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.subscribe(&session, move |this, _, event, cx| {
            let team = match event {
                SessionEvent::Changed(Change::Project {
                    project: p,
                    changes,
                }) => *p == this.project && changes.parts.contains(&ProjectPart::Team),
                SessionEvent::Changed(Change::Reset) => true,
                _ => false,
            };
            if team {
                this.relist(cx);
            }
        });
        let list = ListState::new(0, ListAlignment::Bottom, px(OVERDRAW)).measure_all();
        list.set_follow_mode(FollowMode::Tail);
        let mut pane = Self {
            session,
            project,
            agent,
            infos: Vec::new(),
            run: None,
            path: Vec::new(),
            earlier_open: false,
            loaded: None,
            expanded: HashSet::new(),
            drawn: Vec::new(),
            markdown: HashMap::new(),
            list,
            raw_on: false,
            raw: None,
            raw_scroll: gpui::ScrollHandle::new(),
            listing: None,
            renders: 0,
            _subscription: subscription,
        };
        pane.relist(cx);
        pane
    }

    pub fn agent(&self) -> AgentId {
        self.agent
    }

    pub fn renders(&self) -> usize {
        self.renders
    }

    // ---- what is known of the agent's threads

    /// Asks the daemon for the agent's threads again, one request at a time.
    fn relist(&mut self, cx: &mut Context<Self>) {
        if let Some(again) = &mut self.listing {
            *again = true;
            return;
        }
        self.listing = Some(false);
        let client = self.session.read(cx).client().clone();
        let (project, agent) = (self.project, self.agent);
        cx.spawn(async move |this, cx| {
            let listed = client
                .request(ListThreads {
                    project,
                    agent: Some(agent),
                    task: None,
                })
                .await;
            let _ = this.update(cx, |t, cx| {
                let again = t.listing.take().unwrap_or(false);
                if let Ok(list) = listed {
                    t.infos = list.threads;
                    t.sync(cx);
                }
                if again {
                    t.relist(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The agent's work threads, as runs.
    fn runs(&self, cx: &gpui::App) -> tv::Runs {
        let keep: Vec<ThreadInfo> = self
            .session
            .read(cx)
            .project(self.project, |p, _| {
                self.infos
                    .iter()
                    .filter(|i| tv::is_work(p, &i.key))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        tv::runs(&keep)
    }

    /// The run the pane is on: the one picked, else the current one.
    fn root(&self, cx: &gpui::App) -> Option<ThreadKey> {
        self.run
            .clone()
            .or_else(|| self.runs(cx).current().map(|t| t.key.clone()))
    }

    /// The thread shown: the last subagent opened, else the run.
    pub fn shown_key(&self, cx: &gpui::App) -> Option<ThreadKey> {
        self.path.last().cloned().or_else(|| self.root(cx))
    }

    fn info(&self, key: &ThreadKey) -> Option<&ThreadInfo> {
        self.infos.iter().find(|i| &i.key == key)
    }

    /// Follows the thread that should be shown, if it is not the one followed.
    fn sync(&mut self, cx: &mut Context<Self>) {
        // A run that went away, or that was never an agent's own, is not kept.
        if let Some(run) = &self.run
            && self.info(run).is_none()
        {
            self.run = None;
            self.path.clear();
        }
        // A path follows its run: opened under another run, it is not the thread to be shown.
        let root = self.root(cx);
        if self.path.first().is_some_and(|k| Some(k.parent()) != root) {
            self.path.clear();
        }
        let want = self.shown_key(cx);
        if self.loaded.as_ref().map(|l| &l.key) != want.as_ref() {
            self.load(want, cx);
        }
        // The raw terminal is the shown run's: a thread of a subagent has none.
        if self.raw_on {
            self.ensure_raw(cx);
        }
    }

    fn load(&mut self, key: Option<ThreadKey>, cx: &mut Context<Self>) {
        self.loaded = None;
        self.drawn.clear();
        self.list.reset(0);
        self.list.set_follow_mode(FollowMode::Tail);
        let Some(key) = key else {
            cx.notify();
            return;
        };
        let client = self.session.read(cx).client().clone();
        let project = self.project;
        let followed = key.clone();
        let follow = cx.spawn(async move |this, cx| {
            let mut stream = match client
                .follow_thread(project, followed.clone(), Cursor::default())
                .await
            {
                Ok(s) => s,
                Err(_) => return,
            };
            while let Some((_, row)) = stream.next().await {
                if this.update(cx, |t, cx| t.row(&followed, row, cx)).is_err() {
                    return;
                }
            }
        });
        self.loaded = Some(Loaded {
            key,
            view: View::default(),
            items: Vec::new(),
            dirty: false,
            _follow: follow,
        });
        cx.notify();
    }

    fn row(&mut self, key: &ThreadKey, row: Row, cx: &mut Context<Self>) {
        let Some(loaded) = self.loaded.as_mut().filter(|l| &l.key == key) else {
            return;
        };
        // What changes how a thread stands is told to the list of threads.
        let stands = matches!(
            &row.item,
            RowItem::Entry {
                item: Entry::Subagent { .. } | Entry::TurnEnded { .. } | Entry::TurnStarted
            }
        );
        loaded.view.push(row);
        loaded.dirty = true;
        if stands {
            self.relist(cx);
        }
        cx.notify();
    }

    // ---- what the builder does

    /// Shows another run of the agent, picked by the builder.
    pub fn pick_run(&mut self, key: ThreadKey, cx: &mut Context<Self>) {
        self.run = Some(key);
        self.path.clear();
        self.sync(cx);
        cx.notify();
    }

    /// Opens the thread of the subagent a call started, with the way back to this one.
    pub fn open_child(&mut self, call: &str, cx: &mut Context<Self>) {
        let Some(parent) = self.shown_key(cx) else {
            return;
        };
        if parent.is_child() {
            return;
        }
        let key = parent.child(call.to_owned());
        // The root stays what it is while the child is open, even while the pane follows the
        // current run: another run starting must not move the pane out from under it.
        self.run.get_or_insert_with(|| parent.clone());
        self.path.push(key);
        self.sync(cx);
        cx.notify();
    }

    /// Goes back to the thread that started the one shown. Returns whether there was one.
    pub fn back(&mut self, cx: &mut Context<Self>) -> bool {
        if self.path.pop().is_none() {
            return false;
        }
        self.sync(cx);
        cx.notify();
        true
    }

    /// Goes back to the `depth`th thread of the path, 0 being the run.
    pub fn go_to(&mut self, depth: usize, cx: &mut Context<Self>) {
        self.path.truncate(depth);
        self.sync(cx);
        cx.notify();
    }

    pub fn toggle(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.expanded.remove(key) {
            self.expanded.insert(key.to_owned());
        }
        cx.notify();
    }

    pub fn set_earlier_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.earlier_open = open;
        cx.notify();
    }

    /// Shows or hides the raw terminal of the run shown.
    pub fn set_raw(&mut self, on: bool, cx: &mut Context<Self>) {
        self.raw_on = on;
        if on {
            self.ensure_raw(cx);
        }
        cx.notify();
    }

    pub fn raw_on(&self) -> bool {
        self.raw_on
    }

    /// Whether the run the pane is on has a terminal to show.
    pub fn has_terminal(&self, cx: &gpui::App) -> bool {
        self.root(cx)
            .and_then(|k| self.info(&k))
            .is_some_and(|i| i.terminal)
    }

    fn ensure_raw(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root(cx) else {
            self.raw = None;
            return;
        };
        if self.raw.as_ref().is_some_and(|r| r.driver == root.driver) {
            return;
        }
        self.raw = None;
        if !self.info(&root).is_some_and(|i| i.terminal) {
            return;
        }
        let driver = root.driver;
        let chrome = self
            .info(&root)
            .and_then(|i| i.harness)
            .and_then(|h| {
                self.session.read(cx).project(self.project, |_, d| {
                    d.harness(h).and_then(|h| Chrome::of(&h.kind))
                })
            })
            .flatten();
        let (cols, rows) = raw::DEFAULT_SIZE;
        let view = cx.new(|cx| TerminalView::new(Sizing::Recorded(chrome), cols, rows, cx));
        let client = self.session.read(cx).client().clone();
        let project = self.project;
        let follow = {
            let (client, view) = (client.clone(), view.downgrade());
            cx.spawn(async move |this, cx| {
                let mut stream = match client.follow_terminal(project, driver, None).await {
                    Ok(stream) => stream,
                    Err(e) => {
                        let _ = this.update(cx, |t, cx| {
                            if let Some(r) = t.raw.as_mut().filter(|r| r.driver == driver) {
                                r.state = RawState::Refused(raw::refusal(&e));
                            }
                            cx.notify();
                        });
                        return;
                    }
                };
                let _ = this.update(cx, |t, cx| {
                    if let Some(r) = t.raw.as_mut().filter(|r| r.driver == driver) {
                        r.state = RawState::Following;
                    }
                    cx.notify();
                });
                while let Some((_, chunk)) = stream.next().await {
                    if view.update(cx, |v, cx| raw::feed(v, chunk, cx)).is_err() {
                        return;
                    }
                }
            })
        };
        // A live driver's program is asked to draw at the pane's size; one that has ended is
        // left at the size it last drew at.
        let pane = cx.subscribe(&view, move |this, _, cells: &crate::term::PaneCells, cx| {
            let live = this
                .session
                .read(cx)
                .project(this.project, |p, _| {
                    p.driver(driver).is_some_and(|d| d.state.is_live())
                })
                .unwrap_or(false);
            if !live {
                return;
            }
            let (min, max) = (
                x100_proto::ResizeTerminal::MIN,
                x100_proto::ResizeTerminal::MAX,
            );
            let (cols, rows) = (
                cells.cols.clamp(min.0, max.0),
                cells.rows.clamp(min.1, max.1),
            );
            let client = this.session.read(cx).client().clone();
            cx.background_spawn(async move {
                let _ = client.resize_terminal(project, driver, cols, rows).await;
            })
            .detach();
        });
        self.raw = Some(Raw {
            driver,
            view,
            state: RawState::Opening,
            _follow: follow,
            _pane: pane,
        });
    }

    // ---- what is laid out

    /// Lays out what arrived since the last frame: only from the first item that differs, so
    /// what is on view stays where it is.
    fn rebuild(&mut self) {
        let Some(loaded) = self.loaded.as_mut().filter(|l| l.dirty) else {
            return;
        };
        loaded.dirty = false;
        loaded.items = tv::items(&loaded.view);
        self.relayout();
    }

    fn relayout(&mut self) {
        let Some(loaded) = &self.loaded else { return };
        let open_in = |s: &Shown| -> Vec<String> {
            let mut keys: Vec<String> = Vec::new();
            if self.expanded.contains(&s.key) {
                keys.push(s.key.clone());
            }
            if let Item::Work(w) = &s.item {
                keys.extend(
                    w.tools
                        .iter()
                        .map(|t| format!("call:{}", t.call))
                        .filter(|k| self.expanded.contains(k)),
                );
            }
            keys
        };
        let next: Vec<Drawn> = loaded
            .items
            .iter()
            .map(|s| Drawn {
                shown: s.clone(),
                open: open_in(s),
            })
            .collect();
        let same = self
            .drawn
            .iter()
            .zip(&next)
            .take_while(|(a, b)| a == b)
            .count();
        if same < self.drawn.len() || next.len() != self.drawn.len() {
            self.list.splice(same..self.drawn.len(), next.len() - same);
        }
        self.drawn = next;
    }

    fn markdown(&mut self, key: &str, text: &str) -> &Markdown {
        let entry = self
            .markdown
            .entry(key.to_owned())
            .or_insert_with(|| (text.len(), Markdown::parse(text)));
        if entry.0 != text.len() {
            *entry = (text.len(), Markdown::parse(text));
        }
        &entry.1
    }

    // ---- what tests read

    /// The items of the thread shown, as text.
    pub fn items_shown(&self, cx: &gpui::App) -> Vec<ItemShown> {
        let Some(loaded) = &self.loaded else {
            return Vec::new();
        };
        let live = self.info(&loaded.key).is_some_and(tv::live);
        let _ = cx;
        tv::items(&loaded.view)
            .iter()
            .map(|s| {
                let open = self.expanded.contains(&s.key);
                match &s.item {
                    Item::Input { text, .. } => ItemShown {
                        kind: "input",
                        text: tv::first_line(text),
                        open: if open { vec![text.clone()] } else { vec![] },
                    },
                    Item::Message { text, .. } => ItemShown {
                        kind: "message",
                        text: text.clone(),
                        open: vec![],
                    },
                    Item::Thinking { text, .. } => ItemShown {
                        kind: "thinking",
                        text: first_line(text),
                        open: if open { vec![text.clone()] } else { vec![] },
                    },
                    Item::Work(w) => ItemShown {
                        kind: "work",
                        text: w.summary(),
                        open: if open {
                            w.tools
                                .iter()
                                .flat_map(|t| {
                                    let mut rows = vec![call_line(t)];
                                    if self.expanded.contains(&format!("call:{}", t.call)) {
                                        rows.push(call_input(t));
                                        if let Some((out, _)) = call_output(t) {
                                            rows.push(out.to_owned());
                                        }
                                    }
                                    rows
                                })
                                .collect()
                        } else {
                            vec![]
                        },
                    },
                    Item::Delegated(t) => ItemShown {
                        kind: "delegated",
                        text: format!("Delegated {}", call_line(t)),
                        open: vec![],
                    },
                    Item::Subagent(sub) => ItemShown {
                        kind: "subagent",
                        text: format!(
                            "{} · {}",
                            tv::sub_title(sub),
                            tv::sub_state(sub, live).word()
                        ),
                        open: vec![],
                    },
                    Item::Action(a) => ItemShown {
                        kind: "action",
                        text: tv::action_line(a),
                        open: vec![],
                    },
                    Item::Separator(at, what) => ItemShown {
                        kind: "separator",
                        text: what.words(at.turn),
                        open: vec![],
                    },
                    Item::Pack(_, chars) => ItemShown {
                        kind: "pack",
                        text: format!("Started from a start pack of {chars} characters"),
                        open: vec![],
                    },
                }
            })
            .collect()
    }

    /// The last line the thread said or thought, for the collapsed strip under the team.
    pub fn latest_thought(&self) -> Option<String> {
        let loaded = self.loaded.as_ref()?;
        loaded.view.blocks.iter().rev().find_map(|b| match b {
            x100_core::thread::Block::Text(_, t) | x100_core::thread::Block::Thinking(_, t) => t
                .lines()
                .rev()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .map(str::to_owned),
            _ => None,
        })
    }

    /// The key of each item, in order, for tests to toggle by.
    pub fn item_keys(&self) -> Vec<String> {
        self.loaded
            .as_ref()
            .map(|l| tv::items(&l.view).into_iter().map(|s| s.key).collect())
            .unwrap_or_default()
    }

    /// The path of threads shown, the run first.
    pub fn trail(&self, cx: &gpui::App) -> Vec<ThreadKey> {
        self.root(cx)
            .into_iter()
            .chain(self.path.iter().cloned())
            .collect()
    }

    /// The runs the selector offers: going ones, then earlier ones, with whether each is going.
    pub fn run_keys(&self, cx: &gpui::App) -> Vec<(ThreadKey, bool)> {
        let runs = self.runs(cx);
        runs.active
            .iter()
            .map(|t| (t.key.clone(), true))
            .chain(runs.earlier.iter().map(|t| (t.key.clone(), false)))
            .collect()
    }

    pub fn info_of(&self, key: &ThreadKey) -> Option<ThreadInfo> {
        self.info(key).cloned()
    }

    /// The foot's words and count, for the thread shown.
    pub fn foot(&self, cx: &gpui::App) -> Option<tv::Foot> {
        let loaded = self.loaded.as_ref()?;
        let info = self.info(&loaded.key)?;
        let _ = cx;
        Some(tv::foot(info, &loaded.view))
    }

    /// The raw terminal's view, while there is one: its pane, size and program's box.
    pub fn raw_terminal(&self) -> Option<Entity<TerminalView>> {
        self.raw.as_ref().map(|r| r.view.clone())
    }

    pub fn raw_shown(&self, cx: &gpui::App) -> Option<RawShown> {
        self.raw.as_ref().map(|r| r.shown(cx))
    }

    // ---- drawing

    fn now() -> Timestamp {
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
        Timestamp::from_millis(ms)
    }

    fn bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let runs = self.runs(cx);
        let root = self.root(cx);
        let labels: Vec<(ThreadKey, String, bool)> = self
            .session
            .read(cx)
            .project(self.project, |p, _| {
                runs.active
                    .iter()
                    .chain(&runs.earlier)
                    .map(|t| {
                        (
                            t.key.clone(),
                            format!(
                                "Run {} · {} · {}",
                                tv::number(p, &t.key),
                                tv::run_title(p, t),
                                tv::run_state(t)
                            ),
                            tv::live(t),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let active = labels.iter().filter(|(_, _, live)| *live).count();
        let earlier = labels.len() - active;
        let has_terminal = self.has_terminal(cx);
        let raw_on = self.raw_on;
        div()
            .debug_selector(|| "thread-bar".into())
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(12.))
            .py(px(6.))
            .border_b_1()
            .border_color(theme::line())
            .text_size(px(theme::TINY))
            .children(
                labels
                    .iter()
                    .take(active)
                    .enumerate()
                    .map(|(i, (key, label, _))| {
                        let on = root.as_ref() == Some(key);
                        let key = key.clone();
                        widgets::clickable_active(("run", i), on)
                            .debug_selector(move || format!("run-{i}"))
                            .flex_none()
                            .max_w(px(320.))
                            .px(px(9.))
                            .py(px(4.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .when(on, |d| d.bg(theme::selected()))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.pick_run(key.clone(), cx)),
                            )
                            .child(widgets::dot(6., theme::live()))
                            .child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(select::label(label.clone())),
                            )
                    }),
            )
            .when(earlier > 0, |d| {
                d.child(
                    widgets::clickable_active("earlier-runs", self.earlier_open)
                        .debug_selector(|| "earlier-runs".into())
                        .flex_none()
                        .px(px(9.))
                        .py(px(4.))
                        .rounded_full()
                        .on_click(cx.listener(|this, _, _, cx| {
                            let open = !this.earlier_open;
                            this.set_earlier_open(open, cx);
                        }))
                        .child(format!(
                            "{} earlier run{} {}",
                            earlier,
                            if earlier == 1 { "" } else { "s" },
                            if self.earlier_open {
                                "\u{25be}"
                            } else {
                                "\u{25b8}"
                            }
                        )),
                )
            })
            .child(div().flex_1())
            .child(
                widgets::clickable_active("raw-terminal", raw_on)
                    .debug_selector(|| "raw-terminal".into())
                    .flex_none()
                    .px(px(9.))
                    .py(px(4.))
                    .rounded_full()
                    .when(raw_on, |d| d.bg(theme::selected()))
                    .when(!has_terminal, |d| d.opacity(0.3))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let on = !this.raw_on;
                        this.set_raw(on, cx);
                    }))
                    .child("Raw terminal"),
            )
            .into_any_element()
    }

    fn earlier(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.earlier_open {
            return None;
        }
        let runs = self.runs(cx);
        let root = self.root(cx);
        let rows: Vec<(ThreadKey, String)> = self
            .session
            .read(cx)
            .project(self.project, |p, _| {
                runs.earlier
                    .iter()
                    .map(|t| {
                        (
                            t.key.clone(),
                            format!(
                                "Run {} · {} · {}{}",
                                tv::number(p, &t.key),
                                tv::run_title(p, t),
                                tv::run_state(t),
                                t.started
                                    .map(|at| format!(" · {}", x100_client::words::moment(at)))
                                    .unwrap_or_default()
                            ),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(
            div()
                .debug_selector(|| "earlier-list".into())
                .flex_none()
                .w_full()
                .flex()
                .flex_col()
                .px(px(12.))
                .py(px(4.))
                .border_b_1()
                .border_color(theme::line())
                .text_size(px(theme::TINY))
                .children(rows.into_iter().enumerate().map(|(i, (key, label))| {
                    let on = root.as_ref() == Some(&key);
                    widgets::clickable_active(("earlier", i), on)
                        .debug_selector(move || format!("earlier-{i}"))
                        .px(px(6.))
                        .py(px(4.))
                        .rounded(px(6.))
                        .when(on, |d| d.bg(theme::selected()))
                        .on_click(cx.listener(move |this, _, _, cx| this.pick_run(key.clone(), cx)))
                        .child(select::label(label))
                }))
                .into_any_element(),
        )
    }

    /// The way back from a subagent's thread: each thread above it, then it.
    fn crumbs(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.path.is_empty() {
            return None;
        }
        let trail = self.trail(cx);
        let names: Vec<String> = self
            .session
            .read(cx)
            .project(self.project, |p, _| {
                trail
                    .iter()
                    .map(|k| match self.info(k) {
                        Some(i) if k.is_child() => {
                            let what = tv::one_line(
                                i.description
                                    .as_deref()
                                    .or(i.kind.as_deref())
                                    .unwrap_or("Subagent"),
                                60,
                            );
                            format!("Subagent · {what}")
                        }
                        Some(i) => format!("Run {}", tv::number(p, &i.key)),
                        None => "Thread".into(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let last = names.len() - 1;
        Some(
            div()
                .debug_selector(|| "thread-crumbs".into())
                .flex_none()
                .w_full()
                .flex()
                .items_center()
                .gap(px(4.))
                .px(px(12.))
                .py(px(6.))
                .text_size(px(theme::SMALL))
                .text_color(theme::dim())
                .child(
                    widgets::clickable("thread-back")
                        .debug_selector(|| "thread-back".into())
                        .px(px(7.))
                        .py(px(3.))
                        .rounded(px(6.))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.back(cx);
                        }))
                        .child("\u{2190} Back"),
                )
                .children(names.into_iter().enumerate().flat_map(move |(i, name)| {
                    let sep = (i > 0).then(|| div().child("\u{203a}").into_any_element());
                    let crumb = if i == last {
                        div()
                            .px(px(6.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text())
                            .child(select::label(name))
                            .into_any_element()
                    } else {
                        widgets::clickable(("thread-crumb", i))
                            .debug_selector(move || format!("thread-crumb-{i}"))
                            .px(px(6.))
                            .py(px(3.))
                            .rounded(px(6.))
                            .on_click(cx.listener(move |this, _, _, cx| this.go_to(i, cx)))
                            .child(select::label(name))
                            .into_any_element()
                    };
                    sep.into_iter().chain(Some(crumb))
                }))
                .into_any_element(),
        )
    }

    fn foot_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let foot = self.foot(cx)?;
        let waiting = foot.waiting.clone()?;
        Some(
            div()
                .debug_selector(|| "thread-foot".into())
                .flex_none()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.))
                .px(px(16.))
                .py(px(8.))
                .text_size(px(theme::SMALL))
                .text_color(theme::muted())
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .debug_selector(|| "thread-waiting".into())
                                .child(select::label(waiting)),
                        )
                        .child(div().flex_1())
                        .child(
                            div()
                                .debug_selector(|| "thread-count".into())
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .px(px(10.))
                                .py(px(3.))
                                .rounded_full()
                                .bg(theme::raised())
                                .text_color(theme::body())
                                .child("\u{263a}")
                                .child(foot.count()),
                        ),
                )
                .children(foot.partial.map(|why| {
                    div()
                        .debug_selector(|| "thread-partial".into())
                        .w_full()
                        .text_size(px(theme::TINY))
                        .text_color(theme::ask())
                        .child(select::label(format!("This capture is partial: {why}.")))
                }))
                .into_any_element(),
        )
    }

    /// One item of the list.
    fn item(&mut self, i: usize, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(shown) = self.drawn.get(i).map(|d| d.shown.clone()) else {
            return div().into_any_element();
        };
        let live = self
            .loaded
            .as_ref()
            .and_then(|l| self.info(&l.key))
            .is_some_and(tv::live);
        let open = self.expanded.contains(&shown.key);
        let key = shown.key.clone();
        let row = |id: SharedString| {
            widgets::clickable_active(id, open)
                .w_full()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(6.))
                .py(px(4.))
                .rounded(px(6.))
                .text_size(px(theme::SMALL))
                .text_color(theme::muted())
        };
        let chevron = |open: bool| {
            div().flex_none().text_size(px(theme::TINY)).child(if open {
                "\u{25b4}"
            } else {
                "\u{25be}"
            })
        };
        let glyph = |g: &'static str| {
            div()
                .flex_none()
                .w(px(18.))
                .flex()
                .justify_center()
                .child(g)
        };
        let line = |text: String| {
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(select::label(text))
        };
        let body = match shown.item {
            Item::Message { text, .. } => {
                let id: SharedString = format!("message-{key}").into();
                let md = self.markdown(&key, &text).render(&id);
                div()
                    .w_full()
                    .px(px(6.))
                    .py(px(6.))
                    .text_size(px(theme::TEXT))
                    .text_color(theme::text())
                    .child(md)
                    .into_any_element()
            }
            Item::Input { text, .. } => {
                let k = key.clone();
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(
                        row(format!("input-{i}").into())
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle(&k, cx)))
                            .child(glyph("\u{21b3}"))
                            .child(line(format!("Input · {}", first_line(&text))))
                            .child(chevron(open)),
                    )
                    .when(open, |d| d.child(text_block(&text, theme::body())))
                    .into_any_element()
            }
            Item::Thinking { text, .. } => {
                let k = key.clone();
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(
                        row(format!("thinking-{i}").into())
                            .debug_selector(move || format!("thinking-{i}"))
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle(&k, cx)))
                            .child(glyph("\u{25cc}"))
                            .child(line(first_line(&text)))
                            .child(chevron(open)),
                    )
                    .when(open, |d| d.child(text_block(&text, theme::muted())))
                    .into_any_element()
            }
            Item::Work(work) => {
                let k = key.clone();
                let errors = work.errors();
                let changes = work
                    .tools
                    .iter()
                    .any(|t| tv::kind(&t.name) == tv::Kind::Change);
                let mut calls: Vec<AnyElement> = Vec::new();
                if open {
                    for (n, t) in work.tools.iter().enumerate() {
                        let call_key = format!("call:{}", t.call);
                        let call_open = self.expanded.contains(&call_key);
                        let ck = call_key.clone();
                        let failed = matches!(t.result, Some((_, true)));
                        calls.push(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .pl(px(18.))
                                .child(
                                    row(format!("call-{i}-{n}").into())
                                        .debug_selector(move || format!("call-{i}-{n}"))
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| this.toggle(&ck, cx)),
                                        )
                                        .child(glyph(if tv::kind(&t.name) == tv::Kind::Command {
                                            "\u{203a}_"
                                        } else {
                                            "\u{2022}"
                                        }))
                                        .child(line(call_line(t)))
                                        .when(failed, |d| {
                                            d.child(
                                                div()
                                                    .flex_none()
                                                    .text_color(theme::error())
                                                    .child("failed"),
                                            )
                                        })
                                        .when(t.result.is_none(), |d| {
                                            d.child(
                                                div()
                                                    .flex_none()
                                                    .text_color(theme::live())
                                                    .child("running"),
                                            )
                                        })
                                        .child(chevron(call_open)),
                                )
                                .when(call_open, |d| {
                                    d.child(text_block(&call_input(t), theme::body())).children(
                                        call_output(t).map(|(out, error)| {
                                            text_block(
                                                &tv::clip_chars(out, OPEN_CHARS),
                                                if error {
                                                    theme::error()
                                                } else {
                                                    theme::muted()
                                                },
                                            )
                                        }),
                                    )
                                })
                                .into_any_element(),
                        );
                    }
                }
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(
                        row(format!("work-{i}").into())
                            .debug_selector(move || format!("work-{i}"))
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle(&k, cx)))
                            .child(glyph(if changes { "\u{270e}" } else { "\u{203a}_" }))
                            .child(line(work.summary()))
                            .when(errors > 0, |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .text_color(theme::error())
                                        .child(format!("{errors} failed")),
                                )
                            })
                            .child(chevron(open)),
                    )
                    .children(calls)
                    .into_any_element()
            }
            Item::Delegated(t) => div()
                .w_full()
                .child(
                    row(format!("delegated-{i}").into())
                        .child(glyph("\u{2197}"))
                        .child(line(format!("Delegated {}", call_line(&t))))
                        .children(t.result.as_ref().map(|_| {
                            div()
                                .flex_none()
                                .text_color(theme::dim())
                                .child("summary only")
                                .debug_selector(|| "summary-only".into())
                        })),
                )
                .into_any_element(),
            Item::Subagent(sub) => {
                let state = tv::sub_state(&sub, live);
                let dot = match state {
                    SubState::Working => theme::link(),
                    SubState::Done => theme::live(),
                    SubState::Failed => theme::error(),
                    SubState::Unfinished => theme::dim(),
                };
                let call = sub.call.clone();
                let model = [sub.kind.clone(), sub.model.clone()]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" · ");
                let elapsed = tv::sub_elapsed(&sub, Self::now());
                let partial = (!sub.partial.is_empty()).then(|| tv::partial_words(&sub.partial));
                div()
                    .w_full()
                    .px(px(6.))
                    .py(px(4.))
                    .child(
                        widgets::clickable_active(format!("subagent-{i}"), true)
                            .debug_selector(move || format!("subagent-{i}"))
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .px(px(12.))
                            .py(px(9.))
                            .rounded(px(10.))
                            .border_1()
                            .border_color(theme::line())
                            .on_click(cx.listener(move |this, _, _, cx| this.open_child(&call, cx)))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(widgets::dot(8., dot))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .text_size(px(theme::TEXT))
                                            .child(select::label(tv::sub_title(&sub))),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_size(px(theme::SMALL))
                                            .text_color(dot)
                                            .child(state.word()),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_size(px(theme::SMALL))
                                            .text_color(theme::muted())
                                            .child(elapsed),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_color(theme::muted())
                                            .child("\u{203a}"),
                                    ),
                            )
                            .when(!model.is_empty(), |d| {
                                d.child(
                                    div()
                                        .pl(px(16.))
                                        .text_size(px(theme::SMALL))
                                        .text_color(theme::muted())
                                        .child(select::label(model)),
                                )
                            })
                            .children(partial.map(|why| {
                                div()
                                    .pl(px(16.))
                                    .text_size(px(theme::TINY))
                                    .text_color(theme::ask())
                                    .child(select::label(format!("Partial: {why}")))
                            })),
                    )
                    .into_any_element()
            }
            Item::Action(a) => div()
                .w_full()
                .child(
                    row(format!("action-{i}").into())
                        .debug_selector(move || format!("action-{i}"))
                        .child(glyph("\u{25c6}"))
                        .child(line(tv::action_line(&a))),
                )
                .into_any_element(),
            Item::Separator(at, what) => {
                let colour = match &what {
                    Separator::TurnEnded(x100_core::transcript::TurnEnd::Failed { .. }) => {
                        theme::error()
                    }
                    _ => theme::dim(),
                };
                separator(what.words(at.turn), colour)
            }
            Item::Pack(_, chars) => separator(
                format!("Started from a start pack of {chars} characters"),
                theme::dim(),
            ),
        };
        div().w_full().px(px(10.)).child(body).into_any_element()
    }

    fn thread_body(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if self.loaded.is_none() {
            return div()
                .p(px(14.))
                .text_size(px(theme::SMALL))
                .text_color(theme::dim())
                .child("No driver has worked for this agent yet.")
                .into_any_element();
        }
        let behind = !self.list.is_following_tail();
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                div()
                    .debug_selector(|| "thread-list".into())
                    .size_full()
                    .child(list(self.list.clone(), cx.processor(Self::item)).size_full()),
            )
            // Scrolled up, the way back to the newest.
            .when(behind, |d| {
                d.child(
                    div().absolute().bottom(px(12.)).right(px(16.)).child(
                        widgets::round_button("latest-output", "\u{2193}")
                            .debug_selector(|| "latest-output".into())
                            .bg(theme::raised())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.list.set_follow_mode(FollowMode::Tail);
                                cx.notify();
                            })),
                    ),
                )
            })
            .into_any_element()
    }

    fn raw_body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(raw) = &self.raw else {
            return div()
                .debug_selector(|| "raw-none".into())
                .p(px(14.))
                .text_size(px(theme::SMALL))
                .text_color(theme::dim())
                .child("This run has no terminal to show.")
                .into_any_element();
        };
        let view = raw.view.clone();
        let notice = match &raw.state {
            RawState::Refused(why) => Some(why.clone()),
            _ => None,
        };
        let height = view.update(cx, |v, _| v.height(window));
        div()
            .debug_selector(|| "raw-terminal-pane".into())
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .bg(gpui::rgb(crate::term::BACKGROUND))
            .children(notice.map(|why| {
                div()
                    .flex_none()
                    .p(px(10.))
                    .text_size(px(theme::SMALL))
                    .text_color(theme::dim())
                    .child(why)
            }))
            .child(
                div()
                    .id("raw-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.raw_scroll)
                    .child(
                        div()
                            .debug_selector(|| "raw-screen".into())
                            .w_full()
                            .h(height)
                            .child(view.cached(StyleRefinement::default().w_full().h(height))),
                    ),
            )
            .into_any_element()
    }
}

/// A thin line with words in the middle: a turn, a driver, a start pack.
fn separator(text: String, colour: gpui::Rgba) -> AnyElement {
    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(6.))
        .py(px(8.))
        .text_size(px(theme::TINY))
        .text_color(colour)
        .child(div().flex_1().h(px(1.)).bg(theme::line()))
        .child(div().flex_none().child(select::label(text)))
        .child(div().flex_1().h(px(1.)).bg(theme::line()))
        .into_any_element()
}

/// A call's input or output, or a thought, as a block of its own.
fn text_block(text: &str, colour: gpui::Rgba) -> AnyElement {
    div()
        .w_full()
        .ml(px(24.))
        .my(px(2.))
        .px(px(10.))
        .py(px(7.))
        .rounded(px(8.))
        .bg(theme::raised())
        .font_family(theme::MONO)
        .text_size(px(theme::TINY))
        .text_color(colour)
        .child(select::text(tv::clip_chars(text, OPEN_CHARS)))
        .into_any_element()
}

impl Render for ThreadPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        self.rebuild();
        let body = if self.raw_on {
            self.raw_body(window, cx)
        } else {
            self.thread_body(cx)
        };
        div()
            .relative()
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(theme::bg())
            .overflow_hidden()
            .child(self.bar(cx))
            .children(self.earlier(cx))
            .children(self.crumbs(cx))
            .child(body)
            .children(if self.raw_on { None } else { self.foot_row(cx) })
    }
}
