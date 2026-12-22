use std::collections::HashMap;
use std::time::Duration;

use gpui::{Context, Entity, FollowMode, ListState, Subscription, Task, prelude::*};
use x100_client::chrome::Chrome;
use x100_client::thread_controller::{self as tc, Adapter, Delivery, Synced, ThreadController};
use x100_client::thread_view::{self as tv, Item, Part, Shown, call_input, call_line, call_output};
use x100_client::{Change, Client};
use x100_core::fold::{DaemonPart, MessageRecord, ProjectPart, ProjectState};
use x100_core::id::{AgentId, ProjectId};
use x100_core::message::{ChatTarget, Route};
use x100_core::thread::{ThreadAddress, ThreadInfo, ThreadItem, ThreadKey};
use x100_proto::ListThreads;

mod card;
mod draw;
mod fork;
mod notices;
mod read_files;
mod run_card;
pub(crate) mod subagents;

pub use card::CardShown;
pub(crate) use run_card::RunCard;

use super::raw::{self, Raw, RawShown, RawState};
use crate::face::Face;
use crate::markdown::Markdown;
use crate::session::{Session, SessionEvent};
use crate::tabs::Open;

const CALL_JUMP_PATIENCE: Duration = Duration::from_secs(10);
use crate::term::{Sizing, TerminalView};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Host {
    Chat,
    Tab,
}

struct Io<'a, 'b> {
    client: Client,
    project: ProjectId,
    cx: &'a mut Context<'b, ThreadPane>,
}

impl Adapter for Io<'_, '_> {
    type Handle = Task<()>;

    fn list(&mut self, agent: AgentId) {
        let (client, project) = (self.client.clone(), self.project);
        self.cx
            .spawn(async move |this, cx| {
                let listed = client
                    .request(ListThreads {
                        project,
                        agent: Some(agent),
                        task: None,
                    })
                    .await;
                let _ = this.update(cx, |t, cx| t.listed(listed.ok().map(|l| l.threads), cx));
            })
            .detach();
    }

    fn follow(&mut self, key: ThreadKey) -> Task<()> {
        let (client, project) = (self.client.clone(), self.project);
        self.cx.spawn(async move |this, cx| {
            let timer = cx.background_executor().clone();
            let address = ThreadAddress::Run(key.clone());
            let sleep = |wait| timer.timer(wait);
            tc::follow(&client, project, address, sleep, |delivery| {
                this.update(cx, |t, cx| t.delivered(&key, delivery, cx))
                    .is_ok()
            })
            .await;
        })
    }

    fn follow_lead(&mut self) -> Task<()> {
        let (client, project) = (self.client.clone(), self.project);
        self.cx.spawn(async move |this, cx| {
            let timer = cx.background_executor().clone();
            let lead = ThreadAddress::lead();
            tc::follow(
                &client,
                project,
                lead,
                |wait| timer.timer(wait),
                |delivery| {
                    let Delivery::Rows(rows) = delivery else {
                        return true;
                    };
                    this.update(cx, |t, cx| t.lead_rows(rows, cx)).is_ok()
                },
            )
            .await;
        })
    }

    fn read_older(&mut self, key: ThreadKey) -> Task<()> {
        let (client, project) = (self.client.clone(), self.project);
        self.cx.spawn(async move |this, cx| {
            let result = tv::read_run(&client, project, &key).await;
            let _ = this.update(cx, |pane, cx| {
                pane.controller
                    .older_arrived(key, result.map_err(|e| e.to_string()));
                pane.dirty = true;
                cx.notify();
            });
        })
    }
}

#[derive(PartialEq)]
struct Drawn {
    shown: Shown,
    open: Vec<String>,
    in_fold: bool,
    in_activity: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemShown {
    pub kind: &'static str,
    pub text: String,
    pub open: Vec<String>,
}

pub struct LeadChat {
    pub main: gpui::WeakEntity<crate::tabs::MainPanel>,
    pub composer: Entity<crate::chat::Composer>,
    pub conversation: Entity<ChatTarget>,
}

pub struct Place {
    list: ListState,
    drawn: Vec<Drawn>,
}

pub struct ThreadPane {
    session: Entity<Session>,
    project: ProjectId,
    controller: ThreadController<Task<()>>,
    dirty: bool,
    host: Host,
    chat: Option<LeadChat>,
    drawn: Vec<Drawn>,
    markdown: HashMap<String, (String, Markdown, x100_proto::FileFrom)>,
    list: ListState,
    raw_on: bool,
    tools: Option<(bool, Entity<crate::tool_usage::ToolUsageView>, Subscription)>,
    raw: Option<Raw>,
    raw_scroll: gpui::ScrollHandle,
    menu: Option<subagents::Menu>,
    tick: Option<gpui::Task<()>>,
    forking: Option<crate::notice::Outcome>,
    detail: Option<String>,
    indicator: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
    renders: usize,
    copied: Entity<crate::thread::Copied>,
    pressing: HashMap<String, crate::notice::Outcome>,
    _conversation: Option<Subscription>,
    _subscriptions: [Subscription; 2],
}

impl gpui::EventEmitter<Open> for ThreadPane {}

impl ThreadPane {
    pub fn lead(
        session: Entity<Session>,
        project: ProjectId,
        agent: AgentId,
        chat: LeadChat,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut pane = Self::with(
            session,
            project,
            ThreadController::new(agent),
            Host::Chat,
            cx,
        );
        pane.talk_in(chat, cx);
        let mut io = pane.io(cx);
        pane.controller.follow_lead(&mut io);
        pane
    }

    fn talk_in(&mut self, chat: LeadChat, cx: &mut Context<Self>) {
        self._conversation = Some(cx.observe(&chat.conversation, |pane, _, cx| {
            pane.dirty = true;
            cx.notify();
        }));
        self.chat = Some(chat);
        self.dirty = true;
    }

    pub(crate) fn turn_to(
        &mut self,
        chat: LeadChat,
        place: Option<Place>,
        cx: &mut Context<Self>,
    ) -> Place {
        self.menu = None;
        self.copied
            .update(cx, |copied, _| *copied = Default::default());
        let next = place.unwrap_or_else(|| Place {
            list: Self::new_list(cx),
            drawn: Vec::new(),
        });
        let left = Place {
            list: std::mem::replace(&mut self.list, next.list),
            drawn: std::mem::replace(&mut self.drawn, next.drawn),
        };
        self.talk_in(chat, cx);
        cx.notify();
        left
    }

    fn new_list(cx: &mut Context<Self>) -> ListState {
        let list = crate::thread::new_list();
        list.set_scroll_handler(cx.listener(|this, e: &gpui::ListScrollEvent, _, cx| {
            if e.visible_range.start == 0 {
                this.controller.clear_history_error();
                this.read_older(cx);
            }
        }));
        list
    }

    pub fn run(
        session: Entity<Session>,
        project: ProjectId,
        key: ThreadKey,
        cx: &mut Context<Self>,
    ) -> Self {
        let controller = ThreadController::for_run(key);
        Self::with(session, project, controller, Host::Tab, cx)
    }

    fn with(
        session: Entity<Session>,
        project: ProjectId,
        controller: ThreadController<Task<()>>,
        host: Host,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.subscribe(&session, move |this, _, event, cx| {
            let change = match event {
                SessionEvent::Changed(change) => change,
                SessionEvent::Reveal(project) | SessionEvent::FocusLead(project)
                    if *project == this.project =>
                {
                    return cx.notify();
                }
                SessionEvent::Open if this.host == Host::Chat => return cx.notify(),
                SessionEvent::FilesMoved(moved) if moved.reaches(this.project) => {
                    this.dirty = true;
                    this.markdown.clear();
                    return cx.notify();
                }
                SessionEvent::Preview => return cx.notify(),
                _ => return,
            };
            let parts = match change {
                Change::Reset => None,
                Change::Daemon(changes)
                    if this.host == Host::Chat
                        && changes.parts.contains(&DaemonPart::Harnesses) =>
                {
                    return cx.notify();
                }
                Change::Project { project, changes } if *project == this.project => {
                    Some(&changes.parts)
                }
                Change::Connection { connected: true } => return this.relist(cx),
                _ => return,
            };
            let has = |part| parts.is_none_or(|p| p.contains(&part));
            if has(ProjectPart::Team) || has(ProjectPart::Tasks) {
                this.markdown.clear();
            }
            this.dirty = true;
            cx.notify();
            if has(ProjectPart::Team) {
                this.relist(cx);
            }
        });
        let copied = cx.new(|_| crate::thread::Copied::default());
        let copies = cx.observe(&copied, |_, _, cx| cx.notify());
        let list = Self::new_list(cx);
        let mut pane = Self {
            session,
            project,
            controller,
            host,
            chat: None,
            dirty: true,
            drawn: Vec::new(),
            markdown: HashMap::new(),
            list,
            raw_on: false,
            tools: None,
            raw: None,
            raw_scroll: gpui::ScrollHandle::new(),
            menu: None,
            tick: None,
            forking: None,
            detail: None,
            indicator: Default::default(),
            renders: 0,
            copied,
            pressing: HashMap::new(),
            _conversation: None,
            _subscriptions: [subscription, copies],
        };
        pane.relist(cx);
        pane
    }

    pub fn agent(&self) -> AgentId {
        self.controller.agent()
    }

    pub fn host(&self) -> Host {
        self.host
    }

    pub fn opened(&self) -> Option<ThreadKey> {
        let run = self.controller.only()?;
        Some(
            self.controller
                .child()
                .cloned()
                .unwrap_or_else(|| ThreadKey::run(self.agent(), run)),
        )
    }

    pub fn renders(&self) -> usize {
        self.renders
    }

    fn io<'a, 'b>(&self, cx: &'a mut Context<'b, Self>) -> Io<'a, 'b> {
        Io {
            client: self.session.read(cx).client().clone(),
            project: self.project,
            cx,
        }
    }

    fn runs(&self, cx: &gpui::App) -> tv::Runs {
        self.session
            .read(cx)
            .project(self.project, |p, _| self.controller.runs(p))
            .unwrap_or_else(|| tv::runs(&[]))
    }

    fn relist(&mut self, cx: &mut Context<Self>) {
        let mut io = self.io(cx);
        self.controller.relist(&mut io);
    }

    fn listed(&mut self, threads: Option<Vec<ThreadInfo>>, cx: &mut Context<Self>) {
        let mut io = self.io(cx);
        let changed = self.controller.listed(threads, &mut io);
        if self.host == Host::Chat {
            let native: Vec<_> = self
                .controller
                .infos()
                .iter()
                .filter(|i| i.key.is_child() && i.state == x100_core::thread::ThreadState::Running)
                .cloned()
                .collect();
            self.session.update(cx, |s, cx| {
                if s.native.get(&self.project) != Some(&native) {
                    s.native.insert(self.project, native);
                    cx.notify();
                }
            });
        }
        if changed {
            self.dirty = true;
            self.sync(cx);
        }
        cx.notify();
    }

    pub fn pinned_run(&self) -> Option<ThreadKey> {
        self.controller.pinned_run().cloned()
    }

    pub fn shown_key(&self, cx: &gpui::App) -> Option<ThreadKey> {
        self.controller.shown_key(&self.runs(cx))
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let runs = self.runs(cx);
        let mut io = self.io(cx);
        let synced = self.controller.sync(&runs, &mut io);
        self.synced(synced, cx);
        if self.raw_on {
            self.ensure_raw(cx);
        }
    }

    fn synced(&mut self, synced: Synced, cx: &mut Context<Self>) {
        self.dirty |= synced.ended;
        if !synced.switched {
            return;
        }
        self.dirty = true;
        self.drawn.clear();
        self.markdown.clear();
        self.list.reset(0);
        self.list.set_follow_mode(FollowMode::Tail);
        cx.notify();
    }

    fn delivered(&mut self, key: &ThreadKey, delivery: Delivery, cx: &mut Context<Self>) {
        let notice = match delivery {
            Delivery::Rows(rows) => return self.rows(key, rows, cx),
            Delivery::Open => None,
            Delivery::Lost(why) => Some(why),
        };
        if self.controller.following(key, notice) {
            cx.notify();
        }
    }

    pub fn follow_notice(&self) -> Option<String> {
        self.controller.follow_notice().map(str::to_owned)
    }

    fn rows(&mut self, key: &ThreadKey, rows: Vec<ThreadItem>, cx: &mut Context<Self>) {
        let mut io = self.io(cx);
        if self.controller.rows(key, rows, &mut io) {
            self.dirty = true;
            cx.notify();
        }
    }

    fn lead_rows(&mut self, rows: Vec<ThreadItem>, cx: &mut Context<Self>) {
        self.controller.lead_rows(rows);
        self.dirty = true;
        cx.notify();
    }

    pub fn follow_newest(&mut self, cx: &mut Context<Self>) {
        self.list.set_follow_mode(FollowMode::Tail);
        cx.notify();
    }

    fn open_child_from(&mut self, index: usize, call: &str, cx: &mut Context<Self>) {
        let row = self
            .drawn
            .get(index)
            .map(|d| d.shown.key.clone())
            .unwrap_or_default();
        let runs = self.runs(cx);
        if let Some(child) = self.controller.child_key(&row, call, &runs) {
            cx.emit(Open::Run(child));
        }
    }

    pub fn toggle(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.controller.is_open(key)
            && let Some(index) = self
                .drawn
                .iter()
                .position(|row| row.in_fold && row.shown.key == key)
            && let Some(parent) = self.drawn[..index].iter().rev().find(|row| !row.in_fold)
            && let Item::Fold(fold) = &parent.shown.item
            && !fold.flip.iter().any(|k| self.controller.is_open(k))
        {
            self.controller.toggle(&parent.shown.key);
        }
        self.toggle_all(std::slice::from_ref(&key.to_owned()), cx);
    }

    pub fn toggle_all(&mut self, keys: &[String], cx: &mut Context<Self>) {
        let mut changed = false;
        for key in keys {
            changed |= self.controller.toggle(key);
        }
        if changed {
            if self.list.logical_scroll_top().item_ix == self.list.item_count() {
                self.list
                    .scroll_by(-self.list.viewport_bounds().size.height);
            }
            self.dirty = true;
            cx.notify();
        }
    }

    fn read_older(&mut self, cx: &mut Context<Self>) {
        if self.controller.history_error().is_some() {
            return;
        }
        let runs = self.runs(cx);
        let mut io = self.io(cx);
        self.controller.read_older(&runs, &mut io);
    }

    pub fn set_raw(&mut self, on: bool, cx: &mut Context<Self>) {
        self.raw_on = on;
        if on {
            self.ensure_raw(cx);
        }
        cx.notify();
    }

    pub fn tools_on(&self) -> bool {
        self.tools.as_ref().is_some_and(|(on, _, _)| *on)
    }

    pub fn toggle_tools(&mut self, cx: &mut Context<Self>) {
        if let Some((on, _, _)) = &mut self.tools {
            *on = !*on;
            return cx.notify();
        }
        let (session, project, agent) = (self.session.clone(), self.project, self.agent());
        let view =
            cx.new(|cx| crate::tool_usage::ToolUsageView::new(session, project, Some(agent), cx));
        let forward = cx.subscribe(&view, |_, _, open: &Open, cx| cx.emit(open.clone()));
        self.tools = Some((true, view, forward));
        cx.notify();
    }

    pub fn raw_on(&self) -> bool {
        self.raw_on
    }

    pub fn has_terminal(&self, cx: &gpui::App) -> bool {
        self.controller.has_terminal(&self.runs(cx))
    }

    fn ensure_raw(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.controller.root(&self.runs(cx)) else {
            self.raw = None;
            return;
        };
        let latest = self
            .session
            .read(cx)
            .project(self.project, |p, _| {
                p.run(root.run).and_then(|r| r.latest())
            })
            .flatten();
        let Some(lease) = latest else {
            self.raw = None;
            return;
        };
        if self.raw.as_ref().is_some_and(|r| r.lease == lease) {
            return;
        }
        self.raw = None;
        if !self.controller.info(&root).is_some_and(|i| i.terminal) {
            return;
        }
        let chrome = self
            .controller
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
                let mut stream = match client.follow_terminal(project, lease, None).await {
                    Ok(stream) => stream,
                    Err(e) => {
                        let _ = this.update(cx, |t, cx| {
                            if let Some(r) = t.raw.as_mut().filter(|r| r.lease == lease) {
                                r.state = RawState::Refused(raw::refusal(&e));
                            }
                            cx.notify();
                        });
                        return;
                    }
                };
                let _ = this.update(cx, |t, cx| {
                    if let Some(r) = t.raw.as_mut().filter(|r| r.lease == lease) {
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
        let pane = cx.subscribe(&view, move |this, _, cells: &crate::term::PaneCells, cx| {
            let live = this
                .session
                .read(cx)
                .project(this.project, |p, _| {
                    p.lease(lease).is_some_and(|d| d.state.is_live())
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
                let _ = client.resize_terminal(project, lease.run, cols, rows).await;
            })
            .detach();
        });
        self.raw = Some(Raw {
            lease,
            view,
            state: RawState::Opening,
            _follow: follow,
            _pane: pane,
        });
    }

    fn rebuild(&mut self, cx: &gpui::App) {
        if !std::mem::take(&mut self.dirty) {
            return;
        }
        let (rows, live) = self
            .session
            .read(cx)
            .project(self.project, |project, _| {
                let live = self
                    .controller
                    .loaded_key()
                    .and_then(|k| self.controller.info(k))
                    .is_some_and(tv::live);
                if let (Some(key), Some(view)) =
                    (self.controller.loaded_key(), self.controller.view())
                    && key.is_child()
                {
                    return (tv::items_for_run(view, key), live);
                }
                let mut older_unread = false;
                let items = self
                    .controller
                    .infos()
                    .iter()
                    .filter_map(|info| {
                        let view = self.controller.view_of(&info.key);
                        older_unread |= view.is_none()
                            && !info.key.is_child()
                            && tv::is_work(project, &info.key);
                        Some(tv::run_items(project, info, view?))
                    })
                    .flatten()
                    .collect();
                let rows = if let Some(chat) = &self.chat {
                    let mut rows = tv::interleave_conversation(
                        items,
                        self.controller.lead_view(),
                        project,
                        older_unread,
                        *chat.conversation.read(cx),
                    );
                    say_each_answer_once(&mut rows, project);
                    rows
                } else {
                    items
                };
                (rows, live)
            })
            .unwrap_or_default();
        let rows = tv::coalesced(rows);
        self.open_call(&rows, cx);
        let rows = tv::folded_with_media(
            rows,
            live,
            |k| self.controller.is_open(k),
            |read| self.has_media([read], cx),
        );
        self.relayout(rows, cx);
    }

    fn pending_call(&self, cx: &gpui::App) -> Option<String> {
        if self.chat.is_some() {
            return None;
        }
        let (key, call, at) = self.session.read(cx).call_jump.clone()?;
        if at.elapsed() > CALL_JUMP_PATIENCE {
            return None;
        }
        let ours = match self.controller.loaded_key() {
            Some(loaded) if key.is_child() => *loaded == key,
            _ => key.agent == self.agent() && self.controller.child().is_none(),
        };
        ours.then_some(call)
    }

    fn open_call(&mut self, rows: &[Shown], cx: &gpui::App) {
        let Some(call) = self.pending_call(cx) else {
            return;
        };
        let held = rows
            .iter()
            .find(|r| matches!(&r.item, Item::Group(g) if g.holds_call(&call)));
        if let Some(row) = held
            && !self.controller.is_open(&row.key)
        {
            self.controller.toggle(&row.key);
        }
    }

    fn reveal_call(&mut self, cx: &mut Context<Self>) {
        let Some(call) = self.pending_call(cx) else {
            return;
        };
        if self.tools_on() {
            self.toggle_tools(cx);
        }
        let found = self
            .drawn
            .iter()
            .position(|d| matches!(&d.shown.item, Item::Group(g) if g.holds_call(&call)));
        if let Some(i) = found {
            self.list.set_follow_mode(FollowMode::Normal);
            self.list.scroll_to(gpui::ListOffset {
                item_ix: i,
                offset_in_item: gpui::px(0.),
            });
            self.session.update(cx, |s, _| s.call_jump = None);
            return;
        }
        let runs = self.runs(cx);
        if self.controller.older_unread(&runs) {
            self.read_older(cx);
        }
    }

    fn reveal(&mut self, cx: &mut Context<Self>) {
        if let Some((project, target, key)) = &self.session.read(cx).jump.clone()
            && *project == self.project
            && self
                .chat
                .as_ref()
                .is_some_and(|c| c.conversation.read(cx) == target)
        {
            if let Some(i) = self.drawn.iter().position(|r| r.shown.key == *key) {
                self.list.set_follow_mode(FollowMode::Normal);
                self.list.scroll_to(gpui::ListOffset {
                    item_ix: i,
                    offset_in_item: gpui::px(0.),
                });
                self.session.update(cx, |s, _| s.jump = None);
            } else {
                self.read_older(cx);
            }
            return;
        }
        let session = self.session.read(cx);
        if self.chat.is_none() || session.revealing() != Some(self.project) {
            return;
        }
        let attention = session.attention_cards(self.project);
        let oldest_open = self.drawn.iter().position(|d| {
            matches!(&d.shown.item, Item::Need(need) if need.is_open()
                && attention.iter().any(|w| w.kind == need.waiting.kind))
        });
        let Some(at) = oldest_open else {
            return;
        };
        self.list.set_follow_mode(FollowMode::Normal);
        self.list.scroll_to(gpui::ListOffset {
            item_ix: at,
            offset_in_item: gpui::px(0.),
        });
        self.session.update(cx, |s, _| s.revealed());
    }

    fn relayout(&mut self, rows: Vec<Shown>, cx: &gpui::App) {
        let open_in = |s: &Shown| -> Vec<String> {
            let mut keys: Vec<String> = Vec::new();
            if self.controller.is_open(&s.key) {
                keys.push(s.key.clone());
            }
            if let Item::Group(g) = &s.item {
                keys.extend(
                    g.parts
                        .iter()
                        .map(|p| format!("{}:{}", s.key, p.key()))
                        .filter(|k| self.controller.is_open(k)),
                );
            }
            keys
        };
        let mut folded_rows = 0usize;
        let mut next: Vec<Drawn> = rows
            .iter()
            .map(|s| {
                let in_fold = folded_rows > 0;
                folded_rows = match &s.item {
                    Item::Fold(fold) if fold.open => fold.rows,
                    _ => folded_rows.saturating_sub(1),
                };
                Drawn {
                    shown: s.clone(),
                    open: open_in(s),
                    in_fold,
                    in_activity: false,
                }
            })
            .collect();
        if let Some(last) = next.iter_mut().rev().find(|row| !row.in_fold)
            && self.busy(cx)
        {
            last.in_activity = match &last.shown.item {
                Item::Group(group) => !self.has_media(group.file_reads(), cx),
                Item::Fold(fold) => {
                    !fold.failed && !self.has_media(fold.file_reads.iter().cloned(), cx)
                }
                _ => false,
            };
        }
        let same = self
            .drawn
            .iter()
            .zip(&next)
            .take_while(|(a, b)| a == b)
            .count();
        if same < self.drawn.len() || next.len() != self.drawn.len() {
            let suffix = self.drawn[same..]
                .iter()
                .rev()
                .zip(next[same..].iter().rev())
                .take_while(|(a, b)| a == b)
                .count();
            let changed = same..self.drawn.len() - suffix;
            if next.len() == self.drawn.len()
                && changed
                    .clone()
                    .all(|i| self.drawn[i].shown.key == next[i].shown.key)
            {
                self.list.remeasure_items(changed);
            } else {
                self.list.splice(changed, next.len() - same - suffix);
            }
        }
        self.drawn = next;
    }

    fn markdown(
        &mut self,
        key: &str,
        text: &str,
        from: x100_proto::FileFrom,
        cx: &gpui::App,
    ) -> &Markdown {
        let (session, project) = (&self.session, self.project);
        let entry = self.markdown.entry(key.to_owned()).or_insert_with(|| {
            (
                text.to_owned(),
                crate::refs::parse(session, project, from, text, cx),
                from,
            )
        });
        if entry.0 != text || entry.2 != from {
            *entry = (
                text.to_owned(),
                crate::refs::parse(session, project, from, text, cx),
                from,
            );
        }
        &entry.1
    }

    pub fn markdown_of(&self, key: &str) -> Option<Markdown> {
        self.markdown.get(key).map(|(_, m, _)| m.clone())
    }

    pub fn items_shown(&self, cx: &gpui::App) -> Vec<ItemShown> {
        let live = self
            .shown_key(cx)
            .as_ref()
            .and_then(|key| self.controller.info(key))
            .is_some_and(tv::live);
        self.drawn
            .iter()
            .map(|drawn| {
                let s = &drawn.shown;
                let open = self.controller.is_open(&s.key);
                match &s.item {
                    Item::Posted(post) => ItemShown {
                        kind: "message",
                        text: post.text.clone(),
                        open: vec![],
                    },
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
                    Item::Group(g) => ItemShown {
                        kind: "work",
                        text: g.summary(),
                        open: if open || drawn.in_fold {
                            g.parts
                                .iter()
                                .flat_map(|part| self.part_lines(&s.key, part))
                                .collect()
                        } else {
                            vec![]
                        },
                    },
                    Item::Delegated(t, _) => ItemShown {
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
                    Item::RunBoundary { title: text, .. } => ItemShown {
                        kind: "divider",
                        text: text.clone(),
                        open: vec![],
                    },
                    Item::Separator(at, what) => ItemShown {
                        kind: "separator",
                        text: what.words(at.turn),
                        open: vec![],
                    },
                    Item::Notices(notices) => ItemShown {
                        kind: "notices",
                        text: notices.line(),
                        open: if open { notices.words() } else { vec![] },
                    },
                    Item::Need(need) => ItemShown {
                        kind: "card",
                        text: x100_client::waiting::label(&need.waiting).to_owned(),
                        open: vec![],
                    },
                    Item::Fold(f) => ItemShown {
                        kind: "fold",
                        text: f.summary.clone(),
                        open: if f.open {
                            vec![format!("{} rows", f.rows)]
                        } else {
                            vec![]
                        },
                    },
                    Item::Pack(_, chars) => ItemShown {
                        kind: "pack",
                        text: tv::pack_words(*chars),
                        open: vec![],
                    },
                }
            })
            .collect()
    }

    fn part_lines(&self, key: &str, part: &Part) -> Vec<String> {
        let open = self.controller.is_open(&format!("{key}:{}", part.key()));
        match part {
            Part::Thinking { text, .. } => {
                let mut rows = vec![format!("thinking: {}", tv::first_line(text))];
                rows.extend(open.then(|| text.clone()));
                rows
            }
            Part::Call { tool, outcome } => {
                let mut rows = vec![call_line(tool)];
                rows.extend(
                    outcome
                        .as_ref()
                        .filter(|_| open || part.failed())
                        .map(tv::outcome_line),
                );
                if open {
                    rows.push(call_input(tool));
                    rows.extend(call_output(tool).map(|(out, _)| out.to_owned()));
                }
                rows
            }
            Part::Outcome(a) => vec![tv::action_line(a)],
        }
    }

    pub fn copied(&self) -> &Entity<crate::thread::Copied> {
        &self.copied
    }

    pub fn latest_thought(&self) -> Option<String> {
        let view = self.controller.view()?;
        view.blocks.iter().rev().find_map(|b| match b {
            x100_core::thread::Block::Text { text: t, .. }
            | x100_core::thread::Block::Thinking(_, t) => t
                .lines()
                .rev()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .map(str::to_owned),
            _ => None,
        })
    }

    pub(crate) fn header(&self, cx: &gpui::App) -> Option<x100_client::thread_view::Header> {
        let key = self.shown_key(cx)?;
        let info = self.controller.info(&key)?;
        self.session.read(cx).project(self.project, |p, d| {
            x100_client::thread_view::header(p, d, info, self.controller.view_of(&key))
        })
    }

    pub(crate) fn face(&self, cx: &gpui::App) -> Option<Face> {
        let key = self.shown_key(cx)?;
        self.session
            .read(cx)
            .project(self.project, |p, d| {
                let face = Face::of_run(p, d, &key)?;
                let info = self.controller.info(&key).filter(|_| key.is_child());
                Some(match info {
                    Some(info) => face.of_child(
                        d,
                        info,
                        x100_client::thread_view::is_active(p, &key, Some(info)),
                    ),
                    None => face,
                })
            })
            .flatten()
    }

    pub fn title_text(&self, cx: &gpui::App) -> Option<String> {
        self.header(cx).map(|h| h.line())
    }

    pub fn delegated_runs(&self) -> Vec<(usize, ThreadKey)> {
        self.drawn
            .iter()
            .enumerate()
            .filter_map(|(i, d)| match &d.shown.item {
                Item::Delegated(_, Some(run)) => Some((i, run.clone())),
                _ => None,
            })
            .collect()
    }

    pub fn item_keys(&self) -> Vec<String> {
        self.drawn.iter().map(|r| r.shown.key.clone()).collect()
    }

    pub fn run_keys(&self, cx: &gpui::App) -> Vec<(ThreadKey, bool)> {
        let runs = self.runs(cx);
        runs.active
            .iter()
            .map(|t| (t.key.clone(), true))
            .chain(runs.earlier.iter().map(|t| (t.key.clone(), false)))
            .collect()
    }

    pub fn raw_terminal(&self) -> Option<Entity<TerminalView>> {
        self.raw.as_ref().map(|r| r.view.clone())
    }

    pub fn raw_shown(&self, cx: &gpui::App) -> Option<RawShown> {
        self.raw.as_ref().map(|r| r.shown(cx))
    }
}

fn posted<'a>(project: &'a ProjectState, key: &str) -> Option<&'a MessageRecord> {
    let (_, id) = key.rsplit_once("message:")?;
    project.message(id.parse().ok()?)
}

fn question_answered<'a>(project: &'a ProjectState, key: &str) -> Option<&'a MessageRecord> {
    let said = posted(project, key).filter(|m| m.message.route == Route::BuilderToLead)?;
    project
        .message(said.message.in_reply_to?)
        .filter(|m| m.message.is_builder_question())
}

fn say_each_answer_once(rows: &mut [Shown], project: &ProjectState) {
    for row in rows {
        let Item::Posted(post) = &mut row.item else {
            continue;
        };
        if post.answered.is_some()
            && let Some(said) = posted(project, &row.key)
        {
            post.text = said.message.body.clone();
        }
        let chosen = question_answered(project, &row.key).and_then(|m| m.message.question.as_ref());
        if let Some(asked) = chosen
            && !asked.options.iter().any(|o| o.label == post.text)
            && let Some(typed) = post.text.strip_prefix(x100_client::questions::FREE_FORM)
        {
            post.text = typed.to_owned();
        }
    }
}
