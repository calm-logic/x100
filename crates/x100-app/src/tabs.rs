use std::collections::{BTreeSet, HashMap};

use crate::zoom::px;
use gpui::{
    AnyView, Bounds, Context, Entity, PathBuilder, Pixels, SharedString, Subscription, Window,
    canvas, div, point, prelude::*,
};
use x100_client::Change;
use x100_client::spec_files::SpecFiles;
use x100_core::fold::ProjectPart;
use x100_core::id::ProjectId;

use crate::agents::{AgentsEvent, AgentsView, Drafts};
use crate::budget::BudgetTab;
use crate::infra::{self, InfraView};
use crate::log::LogView;
use crate::preview::PreviewView;
use crate::session::{Session, SessionEvent};
use crate::settings::SettingsView;
use crate::specs::SpecsView;
use crate::tasks::{TasksEvent, TasksView};
use crate::{theme, widgets};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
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

fn pause_icon(paused: bool) -> impl IntoElement {
    let colour = if paused { theme::ask() } else { theme::text() };
    div().flex_none().size(px(14.)).child(
        canvas(
            |_, _, _| (),
            move |bounds: Bounds<Pixels>, (), window, _| {
                let s = f32::from(bounds.size.width.min(bounds.size.height));
                let o = bounds.origin;
                if paused {
                    let pts = [
                        point(o.x + gpui::px(s * 0.28), o.y + gpui::px(s * 0.16)),
                        point(o.x + gpui::px(s * 0.84), o.y + gpui::px(s * 0.50)),
                        point(o.x + gpui::px(s * 0.28), o.y + gpui::px(s * 0.84)),
                    ];
                    let mut tri = PathBuilder::fill();
                    tri.add_polygon(&pts, true);
                    if let Ok(path) = tri.build() {
                        window.paint_path(path, colour);
                    }
                } else {
                    let bw = gpui::px(s * 0.22);
                    let bh = gpui::px(s * 0.68);
                    let top = o.y + gpui::px(s * 0.16);
                    for left in [0.22, 0.56] {
                        let b =
                            Bounds::new(point(o.x + gpui::px(s * left), top), gpui::size(bw, bh));
                        window.paint_quad(gpui::fill(b, colour).corner_radii(px(1.5)));
                    }
                }
            },
        )
        .size_full(),
    )
}

pub struct Opened;

impl gpui::EventEmitter<Opened> for MainPanel {}

pub struct ShowFile(pub crate::found::FileTarget);

impl gpui::EventEmitter<ShowFile> for MainPanel {}

pub struct MainPanel {
    session: Entity<Session>,
    project: ProjectId,
    open: Tab,
    unseen: BTreeSet<Tab>,
    agents: Entity<AgentsView>,
    others: HashMap<Tab, AnyView>,
    tab_subs: HashMap<Tab, Subscription>,
    pausing: Option<crate::notice::Outcome>,
    spec_files: SpecFiles,
    spec_waiting: Option<x100_core::spec::SpecLink>,
    spec_notice: Option<crate::notice::Outcome>,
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
            _ => {}
        });
        let drafts = cx.new(|_| Drafts::default());
        let agents = cx.new(|cx| AgentsView::new(session.clone(), project, drafts, cx));
        let keys = cx.observe_keystrokes(Self::pressed);
        let agents_sub = cx.subscribe(&agents, |this, _, event: &AgentsEvent, cx| match event {
            AgentsEvent::OpenTask(task) => this.open_task(*task, cx),
            AgentsEvent::OpenRef(found) => this.open_ref(*found, cx),
        });
        let mut panel = Self {
            session,
            project,
            open: Tab::Agents,
            unseen: BTreeSet::new(),
            agents,
            others: HashMap::new(),
            tab_subs: HashMap::from([(Tab::Agents, agents_sub)]),
            pausing: None,
            spec_files: SpecFiles::default(),
            spec_waiting: None,
            spec_notice: None,
            _spec_read: None,
            _subscriptions: [subscription, keys],
        };
        panel.read_spec_files(cx);
        panel
    }

    fn pressed(
        &mut self,
        event: &gpui::KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let session = self.session.read(cx);
        let drawn = session.selected() == Some(self.project)
            && !session.settings_open()
            && !session.choosing_project
            && session.lightbox().is_none();
        if !drawn || event.keystroke.modifiers.modified() || event.keystroke.key != "escape" {
            return;
        }
        if self.open == Tab::Agents {
            let typing = event.context_stack.iter().any(crate::input::takes_text);
            self.agents.update(cx, |a, cx| a.escape(typing, window, cx));
        }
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
                if let Some(link) = this.spec_waiting.take() {
                    this.open_spec_now(&link, cx);
                }
                cx.notify();
            });
        }));
    }

    pub fn agents(&self) -> &Entity<AgentsView> {
        &self.agents
    }

    pub fn open_tab(&self) -> Tab {
        self.open
    }

    pub fn unseen(&self) -> &BTreeSet<Tab> {
        &self.unseen
    }

    pub fn visible_tabs(&self, cx: &gpui::App) -> Vec<Tab> {
        let (show_infra, specs_on) = self
            .session
            .read(cx)
            .project(self.project, |p, _| {
                (
                    infra::has_infra(p),
                    p.project().is_some_and(|p| p.settings.specs),
                )
            })
            .unwrap_or_default();
        let show_specs = specs_on && self.spec_files.shown();
        Tab::ALL
            .into_iter()
            .filter(|t| *t != Tab::Infra || show_infra)
            .filter(|t| *t != Tab::Specs || show_specs)
            .collect()
    }

    pub fn open(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if tab != Tab::Preview {
            self.hidden(cx);
        }
        self.open = tab;
        self.spec_notice = None;
        self.unseen.remove(&tab);
        cx.emit(Opened);
        cx.notify();
    }

    pub fn review(&mut self, task: x100_core::id::TaskId, cx: &mut Context<Self>) {
        self.open(Tab::Tasks, cx);
        let view = self.view(Tab::Tasks, cx);
        if let Ok(tasks) = view.downcast::<TasksView>() {
            tasks.update(cx, |t, cx| t.open_review(task, cx));
        }
    }

    pub fn open_task(&mut self, task: x100_core::id::TaskId, cx: &mut Context<Self>) {
        self.open(Tab::Tasks, cx);
        let view = self.view(Tab::Tasks, cx);
        if let Ok(tasks) = view.downcast::<TasksView>() {
            tasks.update(cx, |t, cx| t.open_task(task, cx));
        }
    }

    pub fn open_ref(&mut self, found: crate::markdown::Ref, cx: &mut Context<Self>) {
        if let Some(place) = crate::refs::resolve(&self.session, self.project, found, cx) {
            crate::refs::open(self, place, cx);
        }
    }

    pub fn show_file(&mut self, target: crate::found::FileTarget, cx: &mut Context<Self>) {
        cx.emit(ShowFile(target));
    }

    pub fn open_run(&mut self, key: x100_core::thread::ThreadKey, cx: &mut Context<Self>) {
        self.open(Tab::Agents, cx);
        self.agents.update(cx, |a, cx| a.open_run(key, cx));
    }

    pub fn open_thread(&mut self, on: x100_core::comment::Target, cx: &mut Context<Self>) {
        use x100_core::comment::Target;
        match on {
            Target::Task(task) => self.open_task(task, cx),
            Target::File(_) => {
                self.open(Tab::Tasks, cx);
                let view = self.view(Tab::Tasks, cx);
                if let Ok(tasks) = view.downcast::<TasksView>() {
                    tasks.update(cx, |t, cx| t.show_thread(on, cx));
                }
            }
        }
    }

    pub fn open_spec(&mut self, link: &x100_core::spec::SpecLink, cx: &mut Context<Self>) {
        if self.spec_files.reading() && !self.visible_tabs(cx).contains(&Tab::Specs) {
            self.spec_waiting = Some(link.clone());
            return;
        }
        self.open_spec_now(link, cx);
    }

    pub fn spec_notice(&self) -> Option<&crate::notice::Outcome> {
        self.spec_notice.as_ref()
    }

    fn open_spec_now(&mut self, link: &x100_core::spec::SpecLink, cx: &mut Context<Self>) {
        if !self.visible_tabs(cx).contains(&Tab::Specs) {
            self.spec_notice = Some(crate::notice::Outcome::Unavailable(
                x100_client::spec_files::NO_SPECS.into(),
            ));
            cx.notify();
            return;
        }
        self.open(Tab::Specs, cx);
        let view = self.view(Tab::Specs, cx);
        if let Ok(view) = view.downcast::<SpecsView>() {
            view.update(cx, |s, cx| s.open_link(link, cx));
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

    pub fn hidden(&mut self, cx: &mut Context<Self>) {
        if let Some(preview) = self.tab_view::<PreviewView>(Tab::Preview) {
            preview.update(cx, |p, _| p.hide());
        }
    }

    pub fn tab_view<V: 'static>(&self, tab: Tab) -> Option<Entity<V>> {
        self.others.get(&tab)?.clone().downcast().ok()
    }

    fn make(&mut self, tab: Tab, cx: &mut Context<Self>) -> AnyView {
        let (session, project) = (self.session.clone(), self.project);
        match tab {
            Tab::Agents => self.agents.clone().into(),
            Tab::Specs => {
                let entity = cx.new(|cx| SpecsView::new(session, project, cx));
                let sub = cx.subscribe(&entity, |this, _, task: &x100_core::id::TaskId, cx| {
                    this.open_task(*task, cx)
                });
                self.tab_subs.insert(Tab::Specs, sub);
                entity.into()
            }
            Tab::Tasks => {
                let entity = cx.new(|cx| TasksView::new(session, project, cx));
                let sub = cx.subscribe(&entity, |this, _, event, cx| match event {
                    TasksEvent::OpenSpec(link) => this.open_spec(link, cx),
                    TasksEvent::OpenRef(found) => this.open_ref(*found, cx),
                    TasksEvent::OpenRun(key) => this.open_run(key.clone(), cx),
                });
                self.tab_subs.insert(Tab::Tasks, sub);
                entity.into()
            }
            Tab::Budget => cx.new(|cx| BudgetTab::new(session, project, cx)).into(),
            Tab::Log => cx.new(|cx| LogView::new(session, project, cx)).into(),
            Tab::Preview => cx.new(|cx| PreviewView::new(session, project, cx)).into(),
            Tab::Infra => cx.new(|cx| InfraView::new(session, project, cx)).into(),
            Tab::Settings => cx.new(|cx| SettingsView::new(session, project, cx)).into(),
        }
    }

    fn view(&mut self, tab: Tab, cx: &mut Context<Self>) -> AnyView {
        if let Some(view) = self.others.get(&tab) {
            return view.clone();
        }
        let view = self.make(tab, cx);
        self.others.insert(tab, view.clone());
        view
    }

    fn changed(&mut self, change: &Change, cx: &mut Context<Self>) {
        if matches!(change, Change::Reset) {
            self.spec_files.forget();
            self.read_spec_files(cx);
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
        let before = self.unseen.len();
        let open = self.open;
        self.unseen.extend(
            changes
                .parts
                .iter()
                .filter_map(|p| Tab::showing(*p))
                .filter(|t| *t != open),
        );
        let bar_changed = changes.parts.contains(&ProjectPart::Sidebar)
            || changes.parts.contains(&ProjectPart::Settings)
            || changes.parts.contains(&ProjectPart::Preview);
        if self.unseen.len() != before || bar_changed {
            cx.notify();
        }
    }
}

impl Render for MainPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.visible_tabs(cx);
        if !visible.contains(&self.open) {
            self.open = Tab::Agents;
        }
        let open = self.open;
        let view = self.view(open, cx);
        let paused = self
            .session
            .read(cx)
            .client()
            .project(self.project)
            .is_some_and(|p| p.is_paused());
        let tabs = visible.into_iter().map(|tab| {
            let name: SharedString = tab.name().into();
            widgets::clickable_active(tab.name(), tab == open)
                .debug_selector(move || format!("tab-{}", tab.name()))
                .relative()
                .flex_none()
                .px(px(10.))
                .py(px(5.))
                .rounded(px(7.))
                .text_size(px(theme::TEXT))
                .when(tab == open, |d| d.bg(theme::selected()))
                .on_click(cx.listener(move |this, _, _, cx| this.open(tab, cx)))
                .child(name)
                .when(self.unseen.contains(&tab), |d| {
                    d.child(
                        widgets::dot(5., theme::live())
                            .absolute()
                            .right(px(3.))
                            .top(px(4.)),
                    )
                })
        });
        let tip: SharedString = if paused {
            "Resume project".into()
        } else {
            "Pause project".into()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .min_w_0()
            .child(
                div()
                    .flex_none()
                    .flex()
                    .gap(px(2.))
                    .px(px(10.))
                    .py(px(8.))
                    .items_center()
                    .children(tabs)
                    .child(div().flex_1())
                    .children(
                        self.spec_notice.as_ref().map(|n| {
                            crate::notice::line(n).debug_selector(|| "spec-notice".into())
                        }),
                    )
                    .children(self.pausing.as_ref().map(crate::notice::line))
                    .when(paused, |d| {
                        d.child(
                            div()
                                .mr(px(4.))
                                .text_size(px(theme::SMALL))
                                .text_color(theme::ask())
                                .child("Paused: no turn starts"),
                        )
                    })
                    .child(
                        widgets::icon_button("pause", tip, paused)
                            .debug_selector(|| "pause".into())
                            .size(px(28.))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_pause(cx)))
                            .child(pause_icon(paused)),
                    ),
            )
            .child(div().flex_1().min_h_0().child(view))
    }
}
