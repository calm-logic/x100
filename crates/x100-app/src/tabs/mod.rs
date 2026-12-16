mod bar;
pub mod item;
mod keys;
mod pages;
pub mod saved;
mod specs;
pub mod strip;
mod views;

use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use gpui::{Context, Entity, EventEmitter, Subscription, Window, div, prelude::*};
use serde::{Deserialize, Serialize};
use x100_client::Change;
use x100_client::spec_files::SpecFiles;
use x100_core::comment::Target;
use x100_core::fold::{ProjectPart, ProjectState};
use x100_core::id::{AgentId, FileId, ProjectId, TaskId};
use x100_core::spec::{SpecLink, SpecList};
use x100_core::thread::ThreadKey;

use crate::agents::Drafts;
use crate::found::FileTarget;
use crate::git::{GitPlace, GitView};
use crate::markdown::{OnRef, Ref};
use crate::session::{Session, SessionEvent};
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
    Specs,
    Tasks,
    Budget,
    Log,
    Preview,
    Infra,
    Settings,
}

impl Tab {
    pub const ALL: [Tab; 7] = [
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
            ProjectPart::Specs => Tab::Specs,
            ProjectPart::Tasks | ProjectPart::Files => Tab::Tasks,
            ProjectPart::Budget => Tab::Budget,
            ProjectPart::Log => Tab::Log,
            ProjectPart::Preview => Tab::Preview,
            ProjectPart::Settings => Tab::Settings,
            ProjectPart::Team
            | ProjectPart::Chat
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
    Page(String),
    Git(GitPlace),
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
    lead_dock: Option<gpui::WeakEntity<crate::dock::Dock>>,
    lead: Option<AgentId>,
    views: HashMap<TabId, Held>,
    drawn: Option<TabId>,
    unchecked: bool,
    awaits_specs: bool,
    spec_waiting: Option<(String, Option<String>)>,
    spec_notice: Option<crate::notice::Outcome>,
    specs_moved: bool,
    saved: Option<strip::Saved>,
    pausing: Option<crate::notice::Outcome>,
    spec_files: SpecFiles,
    spec_list: Option<Rc<Result<SpecList, String>>>,
    _spec_read: Option<gpui::Task<()>>,
    _subscriptions: [Subscription; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Opened;

impl EventEmitter<Opened> for MainPanel {}

impl MainPanel {
    pub fn new(session: Entity<Session>, project: ProjectId, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |this, session, event, cx| match event {
            SessionEvent::Changed(change) => this.changed(change, cx),
            SessionEvent::Selected if session.read(cx).selected() == Some(this.project) => {
                this.look_for_specs(cx);
            }
            SessionEvent::FilesMoved(moved)
                if moved.reaches(this.project)
                    && session.read(cx).selected() == Some(this.project) =>
            {
                this.look_for_specs(cx);
            }
            _ => {}
        });
        let keys = cx.observe_keystrokes(Self::pressed);
        let drafts = cx.new(|_| Drafts::default());
        let saved = saved::read(project, cx);
        let strip = saved.clone().map_or_else(Strip::default, Strip::restore);
        let mut panel = Self {
            session,
            project,
            awaits_specs: strip.shown() == Some(TabId::Core(Tab::Specs)),
            unchecked: saved.is_some(),
            spec_waiting: None,
            spec_notice: None,
            specs_moved: false,
            saved,
            strip,
            bar: Bar::default(),
            titles: HashMap::new(),
            unseen: BTreeSet::new(),
            drafts,
            lead_dock: None,
            lead: None,
            views: HashMap::new(),
            drawn: None,
            pausing: None,
            spec_files: SpecFiles::default(),
            spec_list: None,
            _spec_read: None,
            _subscriptions: [subscription, keys],
        };
        panel.read_spec_files(cx);
        panel.check_restored(cx);
        panel.find_lead(cx);
        panel.settle(cx);
        panel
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

    fn find_lead(&mut self, cx: &mut Context<Self>) {
        let lead = self
            .state(cx, |p| {
                let lead = p.project()?.lead;
                p.latest_run(lead).map(|_| lead)
            })
            .flatten();
        if lead != self.lead {
            self.lead = lead;
            cx.notify();
        }
    }

    fn is_paused(&self, cx: &gpui::App) -> bool {
        self.state(cx, |p| p.is_paused()).unwrap_or(false)
    }

    pub(crate) fn follow_dock(&mut self, dock: &Entity<crate::dock::Dock>, cx: &mut Context<Self>) {
        self.lead_dock = Some(dock.downgrade());
        self.drafts.update(cx, |drafts, cx| drafts.follow(dock, cx));
    }

    fn leave(&mut self) {
        self.awaits_specs = false;
        self.spec_waiting = None;
        self.spec_notice = None;
    }

    pub fn spec_notice(&self) -> Option<&crate::notice::Outcome> {
        self.spec_notice.as_ref()
    }

    pub fn follow(&mut self, open: Open, cx: &mut Context<Self>) {
        if !matches!(&open, Open::Agent(_) | Open::Ref(_))
            && !matches!(&open, Open::File(file) if file.is_media(&self.session, cx))
        {
            cx.emit(Opened);
        }
        self.leave();
        match open {
            Open::Page(url) => self.open_page(url, cx),
            Open::Tab(tab) => self.show(TabId::Core(tab), cx),
            Open::Task(task) => self.open_item(Item::Task(task), cx),
            Open::Review(task) => self.open_item(Item::Review(task), cx),
            Open::Run(key) => self.open_item(Item::Run(key), cx),
            Open::Discussion(file) => self.open_item(Item::Discussion(file), cx),
            Open::File(target) => self.open_file(target, cx),
            Open::Git(place) => self.open_git(place, cx),
            Open::Spec { path, heading } => self.open_spec(path, heading, cx),
            Open::Agent(agent) => {
                let run = self
                    .state(cx, |p| p.latest_run(agent).map(|r| r.run.id))
                    .flatten();
                self.follow(
                    run.map_or(Open::Tab(Tab::Tasks), |run| {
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
        self.reveal_shown();
        self.settle(cx);
    }

    fn open_file(&mut self, target: FileTarget, cx: &mut Context<Self>) {
        if target.is_media(&self.session, cx) {
            return crate::lightbox::open_target(&self.session, target, cx);
        }
        let id = self.strip.open(Item::File(target.clone().whole()));
        self.reveal_shown();
        match self.held::<FileView>(id) {
            Some(view) => view.update(cx, |v, cx| v.turn_to(target, cx)),
            None => {
                let held = self.file(id, target, cx);
                self.views.insert(id, held);
            }
        }
        self.settle(cx);
    }

    fn open_git(&mut self, place: GitPlace, cx: &mut Context<Self>) {
        let id = self.strip.open(Item::Git(place.clone()));
        self.view(id, cx);
        if let Some(view) = self.held::<GitView>(id) {
            view.update(cx, |v, cx| v.turn_to(place, cx));
        }
        self.settle(cx);
    }

    pub fn show(&mut self, id: TabId, cx: &mut Context<Self>) {
        self.leave();
        let before = self.strip.shown();
        self.strip.show(id);
        if before != self.strip.shown() && self.open_tab() == Some(Tab::Specs) {
            self.look_for_specs(cx);
        }
        self.reveal_shown();
        self.settle(cx);
    }

    pub fn close(&mut self, id: TabId, cx: &mut Context<Self>) {
        self.leave();
        self.strip.close(id);
        self.settle(cx);
    }

    fn settle(&mut self, cx: &mut Context<Self>) {
        let shown = self.strip.shown();
        if shown != self.drawn {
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
        let titles = self.session.read(cx).project(self.project, |p, d| {
            item::titles(&items, p, d.settings().build_output_cap)
        });
        let Some(titles) = titles else {
            return;
        };
        let mut titles: HashMap<TabId, Title> = ids.into_iter().zip(titles).collect();
        self.name_from_views(&mut titles, cx);
        if titles != self.titles {
            self.titles = titles;
            cx.notify();
        }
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
            self.find_lead(cx);
            self.retitle(cx);
            cx.notify();
            return;
        }
        if matches!(change, Change::Daemon(_)) {
            return self.retitle(cx);
        }
        let Change::Project { project, changes } = change else {
            return;
        };
        if *project != self.project {
            return;
        }
        self.read_spec_files(cx);
        self.check_restored(cx);
        self.find_lead(cx);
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
