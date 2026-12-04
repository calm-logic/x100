//! The main panel: the tab bar and the open tab. A tab shows a dot when something in it changed
//! while it was not open, from the parts core's `Changes` names.
//!
//! Each tab's view is made in [`MainPanel::make`], the first time the tab is opened, and kept.

use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

use gpui::{
    AnyView, Bounds, BoxShadow, Context, Entity, PathBuilder, Pixels, SharedString, Subscription,
    Window, canvas, div, point, prelude::*, px,
};
use x100_client::Change;
use x100_core::fold::ProjectPart;
use x100_core::id::ProjectId;

use crate::budget::BudgetTab;
use crate::infra::{self, InfraView};
use crate::log::LogView;
use crate::preview::PreviewView;
use crate::session::{Session, SessionEvent};
use crate::settings::SettingsView;
use crate::specs::{SpecsEvent, SpecsView};
use crate::tasks::{TasksEvent, TasksView};
use crate::team::TeamView;
use crate::{theme, widgets};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Tab {
    Team,
    Specs,
    Tasks,
    Budget,
    Log,
    Preview,
    Infra,
    Settings,
}

impl Tab {
    /// In the order `PRODUCT.md` gives. `Infra` is hidden from the tab bar when the project has
    /// no remote infrastructure yet.
    pub const ALL: [Tab; 8] = [
        Tab::Team,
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
            Tab::Team => "Team",
            Tab::Specs => "Specs",
            Tab::Tasks => "Tasks",
            Tab::Budget => "Budget",
            Tab::Log => "Log",
            Tab::Preview => "Preview",
            Tab::Infra => "Infra",
            Tab::Settings => "Settings",
        }
    }

    /// The tab a part of the project's state is shown in. Files and evidence are folded into
    /// task threads on the Tasks tab.
    pub fn showing(part: ProjectPart) -> Option<Tab> {
        Some(match part {
            ProjectPart::Team => Tab::Team,
            ProjectPart::Specs => Tab::Specs,
            ProjectPart::Tasks | ProjectPart::Files => Tab::Tasks,
            ProjectPart::Budget => Tab::Budget,
            ProjectPart::Log => Tab::Log,
            ProjectPart::Preview => Tab::Preview,
            ProjectPart::Settings => Tab::Settings,
            // A look shows wherever a face is drawn, so it dots no one tab.
            ProjectPart::Chat
            | ProjectPart::HeldActions
            | ProjectPart::Sidebar
            | ProjectPart::Looks => return None,
        })
    }
}

struct PauseTooltip(SharedString);

impl Render for PauseTooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(9.))
            .py(px(5.))
            .rounded(px(7.))
            .bg(theme::raised())
            .shadow(vec![BoxShadow {
                color: gpui::hsla(0., 0., 0., 0.55),
                offset: point(px(0.), px(4.)),
                blur_radius: px(14.),
                spread_radius: px(0.),
                inset: false,
            }])
            .text_size(px(theme::TINY))
            .text_color(theme::body())
            .child(self.0.clone())
    }
}

/// Crisp pause (two vertical bars) or resume (play triangle) icon drawn in vector paths.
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
                        point(o.x + px(s * 0.28), o.y + px(s * 0.16)),
                        point(o.x + px(s * 0.84), o.y + px(s * 0.50)),
                        point(o.x + px(s * 0.28), o.y + px(s * 0.84)),
                    ];
                    let mut tri = PathBuilder::fill();
                    tri.add_polygon(&pts, true);
                    if let Ok(path) = tri.build() {
                        window.paint_path(path, colour);
                    }
                } else {
                    let bw = px(s * 0.22);
                    let bh = px(s * 0.68);
                    let top = o.y + px(s * 0.16);
                    for left in [0.22, 0.56] {
                        let b = Bounds::new(point(o.x + px(s * left), top), gpui::size(bw, bh));
                        window.paint_quad(gpui::fill(b, colour).corner_radii(px(1.5)));
                    }
                }
            },
        )
        .size_full(),
    )
}

pub struct MainPanel {
    session: Entity<Session>,
    project: ProjectId,
    open: Tab,
    unseen: BTreeSet<Tab>,
    team: Entity<TeamView>,
    others: HashMap<Tab, AnyView>,
    tab_subs: HashMap<Tab, Subscription>,
    /// What the pause button says beside itself while its request is out or was refused.
    pausing: Option<crate::notice::Outcome>,
    _subscription: Subscription,
}

impl MainPanel {
    pub fn new(session: Entity<Session>, project: ProjectId, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| {
            if let SessionEvent::Changed(change) = event {
                this.changed(change, cx);
            }
        });
        let team = cx.new(|cx| TeamView::new(session.clone(), project, cx));
        let team_sub = cx.subscribe(&team, |this, _, task: &x100_core::id::TaskId, cx| {
            this.open_task(*task, cx)
        });
        Self {
            session,
            project,
            open: Tab::Team,
            unseen: BTreeSet::new(),
            team,
            others: HashMap::new(),
            tab_subs: HashMap::from([(Tab::Team, team_sub)]),
            pausing: None,
            _subscription: subscription,
        }
    }

    pub fn team(&self) -> &Entity<TeamView> {
        &self.team
    }

    pub fn open_tab(&self) -> Tab {
        self.open
    }

    /// The tabs showing a dot.
    pub fn unseen(&self) -> &BTreeSet<Tab> {
        &self.unseen
    }

    /// Tabs currently visible in this project's tab bar.
    pub fn visible_tabs(&self, cx: &gpui::App) -> Vec<Tab> {
        let show_infra = self
            .session
            .read(cx)
            .project(self.project, |p, _| infra::has_infra(p))
            .unwrap_or(false);
        Tab::ALL
            .into_iter()
            .filter(|t| *t != Tab::Infra || show_infra)
            .collect()
    }

    pub fn open(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if tab != Tab::Preview {
            self.hidden(cx);
        }
        self.open = tab;
        self.unseen.remove(&tab);
        cx.notify();
    }

    /// Opens the Tasks tab on the review of `task`'s merge.
    pub fn review(&mut self, task: x100_core::id::TaskId, cx: &mut Context<Self>) {
        self.open(Tab::Tasks, cx);
        let view = self.view(Tab::Tasks, cx);
        if let Ok(tasks) = view.downcast::<TasksView>() {
            tasks.update(cx, |t, cx| t.open_review(task, cx));
        }
    }

    /// Transitions to the Tasks tab and opens `task`'s full-panel detail.
    pub fn open_task(&mut self, task: x100_core::id::TaskId, cx: &mut Context<Self>) {
        self.open(Tab::Tasks, cx);
        let view = self.view(Tab::Tasks, cx);
        if let Ok(tasks) = view.downcast::<TasksView>() {
            tasks.update(cx, |t, cx| t.open_task(task, cx));
        }
    }

    /// Opens what an id in a message or a comment names, as [`crate::refs::place`] says.
    pub fn open_ref(&mut self, found: crate::markdown::Ref, cx: &mut Context<Self>) {
        let place = self
            .session
            .read(cx)
            .project(self.project, |p, _| crate::refs::place(p, found))
            .flatten();
        if let Some(place) = place {
            crate::refs::open(self, place, cx);
        }
    }

    /// Opens a run of an agent: the Team tab on that agent, on that run's thread.
    pub fn open_run(&mut self, key: x100_core::thread::ThreadKey, cx: &mut Context<Self>) {
        self.open(Tab::Team, cx);
        let agent = Some(key.agent);
        let chief = self
            .session
            .read(cx)
            .project(self.project, |p, _| p.project().map(|pr| pr.ceo))
            .flatten();
        self.team.update(cx, |t, cx| {
            // The chief's page is its table; a run of the chief opens its thread instead.
            if chief == agent {
                t.open_thread(key.agent, cx);
            } else {
                t.open(agent, cx);
            }
            // Wide enough to see it: the thread is what was asked for.

            if let Some(pane) = t.threads() {
                pane.update(cx, |p, cx| p.pick_run(key, cx));
            }
        });
    }

    /// Opens a thread: a task's or a file's in Tasks, a spec's or a spec item's in Specs.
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
            Target::SpecItem { spec, item } => self.open_spec(spec, None, Some(item), cx),
            Target::Spec(_) => {
                self.open(Tab::Specs, cx);
                let view = self.view(Tab::Specs, cx);
                if let Ok(specs) = view.downcast::<SpecsView>() {
                    specs.update(cx, |s, cx| s.show_thread(on, cx));
                }
            }
        }
    }

    /// Transitions to the Specs tab and opens a specific spec (and item thread if given).
    pub fn open_spec(
        &mut self,
        spec: x100_core::spec::SpecKind,
        section: Option<String>,
        item: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.open(Tab::Specs, cx);
        let view = self.view(Tab::Specs, cx);
        if let Ok(specs) = view.downcast::<SpecsView>() {
            specs.update(cx, |s, cx| s.open_spec_link(spec, section, item, cx));
        }
    }

    /// Pauses the project, or resumes it when it is paused.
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

    /// The panel is no longer drawn, or its Preview tab is not. The preview's page is a window
    /// of its own over the panel, so it must be told.
    pub fn hidden(&mut self, cx: &mut Context<Self>) {
        if let Some(preview) = self.tab_view::<PreviewView>(Tab::Preview) {
            preview.update(cx, |p, _| p.hide());
        }
    }

    /// The view of a tab that has been opened, as its own type.
    pub fn tab_view<V: 'static>(&self, tab: Tab) -> Option<Entity<V>> {
        self.others.get(&tab)?.clone().downcast().ok()
    }

    fn make(&mut self, tab: Tab, cx: &mut Context<Self>) -> AnyView {
        let (session, project) = (self.session.clone(), self.project);
        match tab {
            Tab::Team => self.team.clone().into(),
            Tab::Specs => {
                let entity = cx.new(|cx| SpecsView::new(session, project, cx));
                let sub = cx.subscribe(&entity, |this, _, event, cx| match event {
                    SpecsEvent::OpenTask(task) => this.open_task(*task, cx),
                    SpecsEvent::OpenRef(found) => this.open_ref(*found, cx),
                });
                self.tab_subs.insert(Tab::Specs, sub);
                entity.into()
            }
            Tab::Tasks => {
                let entity = cx.new(|cx| TasksView::new(session, project, cx));
                let sub = cx.subscribe(&entity, |this, _, event, cx| match event {
                    TasksEvent::OpenSpec {
                        spec,
                        section,
                        item,
                    } => this.open_spec(*spec, section.clone(), item.clone(), cx),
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
            cx.notify();
            return;
        }
        let Change::Project { project, changes } = change else {
            return;
        };
        if *project != self.project {
            return;
        }
        let before = self.unseen.len();
        let open = self.open;
        self.unseen.extend(
            changes
                .parts
                .iter()
                .filter_map(|p| Tab::showing(*p))
                .filter(|t| *t != open),
        );
        // Pause reads Sidebar; Infra visibility reads Settings and Preview.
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
            self.open = Tab::Team;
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
                        widgets::clickable_active("pause", paused)
                            .debug_selector(|| "pause".into())
                            .flex_none()
                            .size(px(28.))
                            .rounded(px(7.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(paused, |d| d.bg(theme::selected()))
                            .tooltip_show_delay(Duration::from_millis(180))
                            .tooltip(move |_, cx| cx.new(|_| PauseTooltip(tip.clone())).into())
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_pause(cx)))
                            .child(pause_icon(paused)),
                    ),
            )
            .child(div().flex_1().min_h_0().child(view))
    }
}
