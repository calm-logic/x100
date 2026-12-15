mod bar;
pub mod item;
pub mod saved;
pub mod strip;
mod views;

use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use gpui::{Context, Entity, EventEmitter, KeystrokeEvent, Subscription, Window, div, prelude::*};
use serde::{Deserialize, Serialize};
use x100_client::Change;
use x100_client::spec_files::SpecFiles;
use x100_core::comment::Target;
use x100_core::fold::{ProjectPart, ProjectState};
use x100_core::id::{AgentId, FileId, ProjectId, TaskId};
use x100_core::spec::SpecLink;
use x100_core::thread::ThreadKey;

use crate::agents::{AgentsView, Drafts};
use crate::found::FileTarget;
use crate::markdown::{OnRef, Ref};
use crate::preview::PreviewView;
use crate::session::{Session, SessionEvent};
use crate::spec_file::SpecFile;
use crate::theme;
use crate::viewer::FileView;
use crate::zoom::px;
use bar::Bar;
pub use item::{Item, Title};
pub use strip::{Strip, TabId};
use views::Held;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tab {
    Agents,
    Specs,
    Tasks,
    Budget,
    Log,
    Preview,
    Infra,
    Settings,
}

impl Tab {
    pub const ALL: [Tab; 8] = [
        Tab::Agents,
        Tab::Specs,
        Tab::Tasks,
        Tab::Budget,
        Tab::Log,
        Tab::Preview,
        Tab::Infra,
        Tab::Settings,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Tab::Agents => "Agents",
            Tab::Specs => "Specs",
            Tab::Tasks => "Tasks",
            Tab::Budget => "Budget",
            Tab::Log => "Log",
            Tab::Preview => "Preview",
            Tab::Infra => "Infra",
            Tab::Settings => "Settings",
        }
    }

    pub fn showing(part: ProjectPart) -> Option<Tab> {
        Some(match part {
            ProjectPart::Team => Tab::Agents,
            ProjectPart::Specs => Tab::Specs,
            ProjectPart::Tasks | ProjectPart::Files => Tab::Tasks,
            ProjectPart::Budget => Tab::Budget,
            ProjectPart::Log => Tab::Log,
            ProjectPart::Preview => Tab::Preview,
            ProjectPart::Settings => Tab::Settings,
            ProjectPart::Chat
            | ProjectPart::HeldActions
            | ProjectPart::Sidebar
            | ProjectPart::Looks => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Open {
    Tab(Tab),
    Task(TaskId),
    Review(TaskId),
    Run(ThreadKey),
    Agent(AgentId),
    File(FileTarget),
    Spec {
        path: String,
        heading: Option<String>,
    },
    Discussion(FileId),
    Ref(Ref),
}

impl From<Target> for Open {
    fn from(on: Target) -> Self {
        match on {
            Target::Task(task) => Open::Task(task),
            Target::File(file) => Open::Discussion(file),
        }
    }
}

impl From<&SpecLink> for Open {
    fn from(link: &SpecLink) -> Self {
        Open::Spec {
            path: link.path().to_owned(),
            heading: Some(link.anchor().to_owned()),
        }
    }
}

pub fn opens_refs<V: EventEmitter<Open>>(cx: &Context<V>) -> OnRef {
    let view = cx.entity().downgrade();
    Rc::new(move |found, _, cx| {
        let _ = view.update(cx, |_, cx| cx.emit(Open::Ref(found)));
    })
}

pub struct MainPanel {
    session: Entity<Session>,
    project: ProjectId,
    strip: Strip,
    bar: Bar,
    titles: HashMap<TabId, Title>,
    unseen: BTreeSet<Tab>,
    drafts: Entity<Drafts>,
    agents: Entity<AgentsView>,
    views: HashMap<TabId, Held>,
    drawn: Option<TabId>,
    unchecked: bool,
    specs_unchecked: bool,
    awaits_specs: bool,
    saved: Option<strip::Saved>,
    pausing: Option<crate::notice::Outcome>,
    spec_files: SpecFiles,
    _spec_read: Option<gpui::Task<()>>,
    _subscriptions: [Subscription; 2],
}

impl MainPanel {
    pub fn new(session: Entity<Session>, project: ProjectId, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |this, session, event, cx| match event {
            SessionEvent::Changed(change) => this.changed(change, cx),
            SessionEvent::Selected if session.read(cx).selected() == Some(this.project) => {
                this.spec_files.forget();
                this.read_spec_files(cx);
            }
            SessionEvent::FilesMoved(moved) if moved.reaches(this.project) => {
                this.look_for_specs(cx);
            }
            _ => {}
        });
        let keys = cx.observe_keystrokes(Self::pressed);
        let drafts = cx.new(|_| Drafts::default());
        let agents = cx.new(|cx| AgentsView::new(session.clone(), project, drafts.clone(), cx));
        let saved = saved::read(project, cx);
        let strip = saved.clone().map_or_else(Strip::default, Strip::restore);
        let mut panel = Self {
            session,
            project,
            awaits_specs: strip.shown() == Some(TabId::Core(Tab::Specs)),
            unchecked: saved.is_some(),
            specs_unchecked: saved.is_some(),
            saved,
            strip,
            bar: Bar::default(),
            titles: HashMap::new(),
            unseen: BTreeSet::new(),
            drafts,
            agents,
            views: HashMap::new(),
            drawn: None,
            pausing: None,
            spec_files: SpecFiles::default(),
            _spec_read: None,
            _subscriptions: [subscription, keys],
        };
        panel.read_spec_files(cx);
        panel.check_restored(cx);
        panel.settle(cx);
        panel
    }

    pub fn agents(&self) -> &Entity<AgentsView> {
        &self.agents
    }

    pub fn strip(&self) -> &Strip {
        &self.strip
    }

    pub fn open_tab(&self) -> Option<Tab> {
        match self.strip.shown()? {
            TabId::Core(tab) => Some(tab),
            TabId::Item(_) => None,
        }
    }

    pub fn shown_item(&self) -> Option<&Item> {
        self.strip.item(self.strip.shown()?)
    }

    pub fn unseen(&self) -> &BTreeSet<Tab> {
        &self.unseen
    }

    pub fn title(&self, id: TabId) -> Option<&Title> {
        self.titles.get(&id)
    }

    pub fn views_made(&self) -> usize {
        self.views.len()
    }

    pub fn tab_view<V: 'static>(&self, tab: Tab) -> Option<Entity<V>> {
        self.held(TabId::Core(tab))
    }

    pub fn shown_view<V: 'static>(&self) -> Option<Entity<V>> {
        self.held(self.strip.shown()?)
    }

    fn held<V: 'static>(&self, id: TabId) -> Option<Entity<V>> {
        self.views.get(&id)?.view.clone().downcast().ok()
    }

    fn state<R>(&self, cx: &gpui::App, f: impl FnOnce(&ProjectState) -> R) -> Option<R> {
        self.session.read(cx).project(self.project, |p, _| f(p))
    }

    fn is_paused(&self, cx: &gpui::App) -> bool {
        self.state(cx, |p| p.is_paused()).unwrap_or(false)
    }

    pub fn follow(&mut self, open: Open, cx: &mut Context<Self>) {
        self.awaits_specs = false;
        match open {
            Open::Tab(tab) => self.show(TabId::Core(tab), cx),
            Open::Task(task) => self.open_item(Item::Task(task), cx),
            Open::Review(task) => self.open_item(Item::Review(task), cx),
            Open::Run(key) => self.open_item(Item::Run(key), cx),
            Open::Discussion(file) => self.open_item(Item::Discussion(file), cx),
            Open::File(target) => self.open_file(target, cx),
            Open::Spec { path, heading } => self.open_spec(path, heading, cx),
            Open::Agent(agent) => {
                let run = self
                    .state(cx, |p| p.latest_run(agent).map(|r| r.run.id))
                    .flatten();
                self.follow(
                    run.map_or(Open::Tab(Tab::Agents), |run| {
                        Open::Run(ThreadKey::run(agent, run))
                    }),
                    cx,
                );
            }
            Open::Ref(found) => {
                if let Some(open) = crate::refs::resolve(&self.session, self.project, found, cx) {
                    self.follow(open, cx);
                }
            }
        }
    }

    fn open_item(&mut self, item: Item, cx: &mut Context<Self>) {
        self.strip.open(item);
        self.settle(cx);
    }

    fn open_file(&mut self, target: FileTarget, cx: &mut Context<Self>) {
        if target.is_media(&self.session, cx) {
            return crate::lightbox::open_target(&self.session, target, cx);
        }
        let id = self.strip.open(Item::File(target.clone().without_line()));
        match self.held::<FileView>(id) {
            Some(view) => view.update(cx, |v, cx| v.turn_to(target, cx)),
            None => {
                let held = self.file(id, target, cx);
                self.views.insert(id, held);
            }
        }
        self.settle(cx);
    }

    fn open_spec(&mut self, path: String, heading: Option<String>, cx: &mut Context<Self>) {
        let id = self.strip.open(Item::Spec(path));
        let view = self.view(id, cx);
        if let (Some(heading), Ok(view)) = (heading, view.downcast::<SpecFile>()) {
            view.update(cx, |v, cx| v.turn_to(heading, cx));
        }
        self.settle(cx);
    }

    pub fn show(&mut self, id: TabId, cx: &mut Context<Self>) {
        self.awaits_specs = false;
        self.strip.show(id);
        self.settle(cx);
    }

    pub fn close(&mut self, id: TabId, cx: &mut Context<Self>) {
        self.awaits_specs = false;
        self.strip.close(id);
        self.settle(cx);
    }

    fn settle(&mut self, cx: &mut Context<Self>) {
        let shown = self.strip.shown();
        if shown != self.drawn {
            if let Some(before) = self.drawn {
                self.hide(before, cx);
            }
            self.drawn = shown;
            self.reveal_shown();
        }
        if let Some(TabId::Core(tab)) = shown {
            self.unseen.remove(&tab);
        }
        let open: BTreeSet<TabId> = self.strip.items().map(|(id, _)| id).collect();
        self.views
            .retain(|id, _| matches!(id, TabId::Core(_)) || open.contains(id));
        self.retitle(cx);
        saved::write(self.project, &self.strip, &mut self.saved, cx);
        cx.notify();
    }

    fn reveal_shown(&self) {
        let tabs = self.strip.tabs();
        if let Some(at) = tabs.iter().position(|id| Some(*id) == self.strip.shown()) {
            self.bar.reveal(at);
        }
    }

    fn retitle(&mut self, cx: &mut Context<Self>) {
        let (ids, items): (Vec<TabId>, Vec<&Item>) = self.strip.items().unzip();
        let Some(titles) = self.state(cx, |p| item::titles(&items, p)) else {
            return;
        };
        let titles: HashMap<TabId, Title> = ids.into_iter().zip(titles).collect();
        if titles != self.titles {
            self.titles = titles;
            cx.notify();
        }
    }

    pub fn hidden(&mut self, cx: &mut Context<Self>) {
        if let Some(shown) = self.strip.shown() {
            self.hide(shown, cx);
        }
    }

    fn hide(&mut self, id: TabId, cx: &mut Context<Self>) {
        if let Some(preview) = self.held::<PreviewView>(id) {
            preview.update(cx, |p, _| p.hide());
        }
        if let Some(file) = self.held::<FileView>(id) {
            file.update(cx, |f, cx| f.hide(cx));
        }
    }

    fn pressed(&mut self, event: &KeystrokeEvent, window: &mut Window, cx: &mut Context<Self>) {
        let session = self.session.read(cx);
        let is_covered = session.selected() != Some(self.project)
            || session.settings_open()
            || session.choosing_project
            || session.lightbox().is_some();
        if is_covered {
            return;
        }
        let typing = event.context_stack.iter().any(crate::input::takes_text);
        let keys = &event.keystroke;
        if keys.key == "escape" && !keys.modifiers.modified() {
            return self.escape(typing, window, cx);
        }
        let in_terminal = |c: &gpui::KeyContext| c.contains(crate::term::TERMINAL);
        if typing || event.context_stack.iter().any(in_terminal) {
            return;
        }
        let held = (keys.modifiers.control, keys.modifiers.platform);
        let to = match (keys.key.as_str(), held, keys.modifiers.shift) {
            ("w", held, false) if held == CLOSE_WITH => {
                return match self.strip.shown() {
                    Some(shown) => self.close(shown, cx),
                    None => {}
                };
            }
            ("tab", (false, false), false) => return window.focus_next(cx),
            ("tab", (false, false), true) => return window.focus_prev(cx),
            ("tab", (true, false), back) => self.strip.beyond(if back { -1 } else { 1 }),
            _ => None,
        };
        if let Some(to) = to {
            self.show(to, cx);
        }
    }

    fn escape(&mut self, typing: bool, window: &Window, cx: &mut Context<Self>) {
        if self.bar.is_dragging() {
            self.bar.cancel();
            return cx.notify();
        }
        if self.open_tab() == Some(Tab::Agents) {
            self.agents.update(cx, |a, cx| a.escape(typing, window, cx));
        }
    }

    fn look_for_specs(&mut self, cx: &mut Context<Self>) {
        if self.spec_files.shown() || self.spec_files.reading() {
            return;
        }
        self.spec_files.forget();
        self.read_spec_files(cx);
    }

    fn read_spec_files(&mut self, cx: &mut Context<Self>) {
        let due = self
            .session
            .read(cx)
            .project(self.project, |p, _| self.spec_files.due(p));
        let Some(Some(at)) = due else {
            return;
        };
        let client = self.session.read(cx).client().clone();
        let project = self.project;
        self._spec_read = Some(cx.spawn(async move |this, cx| {
            let result = client.request(x100_proto::ListSpecs { project }).await;
            let _ = this.update(cx, |this, cx| {
                this.spec_files.arrived(&at, result.as_ref());
                if let Ok(list) = &result {
                    this.check_specs(list);
                }
                this.find_absent(cx);
                if std::mem::take(&mut this.awaits_specs) {
                    this.strip.show(TabId::Core(Tab::Specs));
                }
                this.settle(cx);
            });
        }));
    }

    fn find_absent(&mut self, cx: &mut Context<Self>) {
        let specs = self.spec_files.shown();
        let Some(absent) = self.state(cx, |p| {
            let mut absent = BTreeSet::new();
            if !crate::infra::has_infra(p) {
                absent.insert(Tab::Infra);
            }
            if !specs || !p.project().is_some_and(|p| p.settings.specs) {
                absent.insert(Tab::Specs);
            }
            absent
        }) else {
            return;
        };
        self.strip.set_absent(absent);
        self.settle(cx);
    }

    pub fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        let client = self.session.read(cx).client().clone();
        let project = self.project;
        let paused = client.project(project).is_some_and(|p| p.is_paused());
        self.pausing = Some(crate::notice::Outcome::Working);
        cx.notify();
        crate::notice::run(
            cx,
            async move {
                if paused {
                    client
                        .request(x100_proto::ResumeProject { project })
                        .await
                        .map(drop)
                } else {
                    client
                        .request(x100_proto::PauseProject { project })
                        .await
                        .map(drop)
                }
            },
            |this, result, cx| {
                this.pausing = result.err();
                cx.notify();
            },
        );
    }

    fn changed(&mut self, change: &Change, cx: &mut Context<Self>) {
        if matches!(change, Change::Reset) {
            self.spec_files.forget();
            self.read_spec_files(cx);
            self.check_restored(cx);
            self.retitle(cx);
            cx.notify();
            return;
        }
        let Change::Project { project, changes } = change else {
            return;
        };
        if *project != self.project {
            return;
        }
        self.read_spec_files(cx);
        self.check_restored(cx);
        self.retitle(cx);
        let before = self.unseen.len();
        let open = self.open_tab();
        self.unseen.extend(
            changes
                .parts
                .iter()
                .filter_map(|p| Tab::showing(*p))
                .filter(|t| Some(*t) != open),
        );
        let bar_changed = changes.parts.contains(&ProjectPart::Sidebar)
            || changes.parts.contains(&ProjectPart::Settings);
        if self.unseen.len() != before || bar_changed {
            cx.notify();
        }
    }
}

const CLOSE_WITH: (bool, bool) = if cfg!(target_os = "macos") {
    (false, true)
} else {
    (true, false)
};

impl Render for MainPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.strip.shown();
        let body = match shown.map(|id| self.view(id, cx)) {
            Some(view) => view.into_any_element(),
            None => div()
                .debug_selector(|| "no-tab".into())
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(theme::TEXT))
                .text_color(theme::dim())
                .child("No tab is open. An icon at the top right brings one back.")
                .into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .min_w_0()
            .child(self.draw_bar(window, cx))
            .child(div().flex_1().min_h_0().child(body))
    }
}
