//! The window's root: the projects sidebar, the chat with the selected project's CEO, and the
//! main panel. Before a project's first message the main panel is hidden and the chat fills the
//! rest of the window. With no project selected, a new one is being started: the CEO and the box
//! for its first message.

use std::collections::HashMap;

use gpui::{Context, Entity, StyleRefinement, Subscription, Window, div, prelude::*, px, relative};
use x100_client::Change;
use x100_core::fold::ProjectPart;
use x100_core::id::ProjectId;

use crate::chat::{self, ChatView, StartView};
use crate::needs::NeedsView;
use crate::session::{Aside, Session, SessionEvent};
use crate::settings::DaemonSettingsView;
use crate::sidebar::Sidebar;
use crate::tabs::MainPanel;
use crate::theme;

/// A project's views, made the first time it is selected and kept while the window is open.
pub struct ProjectViews {
    pub chat: Entity<ChatView>,
    pub main: Entity<MainPanel>,
}

/// A project's tab, an agent and a merge to review, to show once its views are drawn.
#[derive(Debug, Clone, Copy)]
struct Pending {
    project: ProjectId,
    tab: Option<crate::tabs::Tab>,
    agent: Option<x100_core::id::AgentId>,
    review: Option<x100_core::id::TaskId>,
}

pub struct Shell {
    session: Entity<Session>,
    sidebar: Entity<Sidebar>,
    projects: HashMap<ProjectId, ProjectViews>,
    /// The start of a new project, made the first time it is shown.
    start: Option<Entity<StartView>>,
    /// What needs the builder, made the first time it is opened.
    needs: Option<Entity<NeedsView>>,
    /// The daemon's own settings, made the first time they are opened.
    settings: Option<Entity<DaemonSettingsView>>,
    /// What to show once the project's views are drawn.
    pending: Option<Pending>,
    /// Whether the selected project had its first message when last drawn.
    started: bool,
    /// The project whose main panel was last drawn.
    drawn: Option<ProjectId>,
    title: String,
    _subscription: Subscription,
}

impl Shell {
    pub fn new(session: Entity<Session>, cx: &mut Context<Self>) -> Self {
        let sidebar = cx.new(|cx| Sidebar::new(session.clone(), cx));
        let subscription = cx.subscribe(&session, |this, _, event, cx| match event {
            SessionEvent::Selected | SessionEvent::Needs => cx.notify(),
            SessionEvent::Changed(Change::Project { project, changes })
                if changes.parts.contains(&ProjectPart::Chat)
                    && Some(*project) == this.session.read(cx).selected() =>
            {
                // The first message opens the main panel, and a name changes the title.
                if this.started != this.selected_started(cx) || this.title != this.title_of(cx) {
                    cx.notify();
                }
            }
            SessionEvent::Changed(Change::Reset | Change::Connection { .. }) => cx.notify(),
            _ => {}
        });
        Self {
            session,
            sidebar,
            projects: HashMap::new(),
            start: None,
            needs: None,
            settings: None,
            pending: None,
            started: false,
            drawn: None,
            title: String::new(),
            _subscription: subscription,
        }
    }

    pub fn session(&self) -> &Entity<Session> {
        &self.session
    }

    pub fn sidebar(&self) -> &Entity<Sidebar> {
        &self.sidebar
    }

    /// The views of a project, once it has been selected.
    pub fn project(&self, project: ProjectId) -> Option<&ProjectViews> {
        self.projects.get(&project)
    }

    /// The start of a new project, once it has been shown.
    pub fn start(&self) -> Option<&Entity<StartView>> {
        self.start.as_ref()
    }

    /// What needs the builder, once it has been opened.
    pub fn needs(&self) -> Option<&Entity<NeedsView>> {
        self.needs.as_ref()
    }

    /// The daemon's own settings, once they have been opened.
    pub fn daemon_settings(&self) -> Option<&Entity<DaemonSettingsView>> {
        self.settings.as_ref()
    }

    /// Shows a project, on `tab` and with `agent` open where they are named. The project must be
    /// selected already.
    pub fn show(
        &mut self,
        project: ProjectId,
        tab: Option<crate::tabs::Tab>,
        agent: Option<x100_core::id::AgentId>,
        cx: &mut Context<Self>,
    ) {
        self.pending = Some(Pending {
            project,
            tab,
            agent,
            review: None,
        });
        cx.notify();
    }

    /// Opens the project's Tasks tab on the review of `task`'s merge.
    pub fn review(
        &mut self,
        project: ProjectId,
        task: x100_core::id::TaskId,
        cx: &mut Context<Self>,
    ) {
        self.pending = Some(Pending {
            project,
            tab: Some(crate::tabs::Tab::Tasks),
            agent: None,
            review: Some(task),
        });
        cx.notify();
    }

    /// The window's title as last set.
    pub fn title(&self) -> &str {
        &self.title
    }

    fn selected_started(&self, cx: &Context<Self>) -> bool {
        let session = self.session.read(cx);
        session
            .selected()
            .and_then(|p| session.project(p, |p, _| chat::started(p)))
            .unwrap_or(false)
    }

    /// "x100" with the selected project's name, or "Untitled" until its CEO names it.
    fn title_of(&self, cx: &Context<Self>) -> String {
        let session = self.session.read(cx);
        match session.selected() {
            Some(p) => {
                let name = session.project(p, |p, _| crate::words::project_name(Some(p)));
                format!("x100 · {}", name.unwrap_or_default())
            }
            None => "x100".into(),
        }
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A notification is not sent for what the builder is looking at, which needs the focus.
        let active = window.is_window_active();
        self.session.update(cx, |s, _| s.set_active(active));
        let session = self.session.read(cx);
        let aside = session.aside();
        let selected = session.selected();
        let down = (!session.connected()).then(|| match session.client().mismatch() {
            Some(m) => crate::other_build::says(&m),
            None => "Reconnecting to the daemon…".into(),
        });
        self.started = self.selected_started(cx);
        let title = self.title_of(cx);
        // Told to the platform only when it changes: this runs on every frame.
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }

        let views = selected.map(|project| {
            let session = self.session.clone();
            let views = self
                .projects
                .entry(project)
                .or_insert_with(|| ProjectViews {
                    chat: cx.new(|cx| ChatView::new(session.clone(), project, window, cx)),
                    main: cx.new(|cx| MainPanel::new(session, project, cx)),
                });
            (views.chat.clone(), views.main.clone())
        });
        if let (
            Some((_, main)),
            Some(Pending {
                project: p,
                tab,
                agent,
                review,
            }),
        ) = (&views, self.pending)
            && Some(p) == selected
        {
            self.pending = None;
            main.update(cx, |m, cx| {
                if let Some(tab) = tab {
                    m.open(tab, cx);
                }
                if agent.is_some() {
                    m.team().update(cx, |t, cx| t.open(agent, cx));
                }
                if let Some(task) = review {
                    m.review(task, cx);
                }
            });
        }

        // A main panel that stops being drawn is told, for the preview's page over it.
        let drawn = selected.filter(|_| self.started && aside.is_none());
        if drawn != self.drawn {
            if let Some(views) = self.drawn.and_then(|p| self.projects.get(&p)) {
                views.main.update(cx, |m, cx| m.hidden(cx));
            }
            self.drawn = drawn;
        }

        let body = div().flex_1().min_w_0().h_full().flex();
        let shell = cx.entity().downgrade();
        let body = match views {
            _ if aside == Some(Aside::Needs) => {
                let session = self.session.clone();
                let needs = self
                    .needs
                    .get_or_insert_with(|| cx.new(|cx| NeedsView::new(session, shell, cx)));
                body.child(needs.clone())
            }
            _ if aside == Some(Aside::Settings) => {
                let session = self.session.clone();
                let settings = self.settings.get_or_insert_with(|| {
                    cx.new(|cx| DaemonSettingsView::new(session, shell, cx))
                });
                body.child(settings.clone())
            }
            None => {
                let session = self.session.clone();
                // The first run is a daemon with no project yet.
                let first_run = session
                    .read(cx)
                    .client()
                    .with_state(|s| s.projects.is_empty());
                let start = self.start.get_or_insert_with(|| {
                    cx.new(|cx| StartView::new(session, first_run, window, cx))
                });
                body.child(start.clone())
            }
            Some((chat, _)) if !self.started => {
                body.child(chat.cached(StyleRefinement::default().size_full()))
            }
            // The main panel is not cached: its rows change often, and a dirty cached view
            // redraws everything under it, row caches included.
            Some((chat, main)) => body
                .child(
                    div()
                        .h_full()
                        .w(relative(theme::CHAT_SHARE))
                        .flex_none()
                        .border_r_1()
                        .border_color(theme::line())
                        .child(chat.cached(StyleRefinement::default().size_full())),
                )
                .child(div().flex_1().min_w_0().h_full().child(main)),
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::bg())
            .text_color(theme::text())
            .font_family(theme::FONT)
            .when_some(down, |d, down| {
                d.child(
                    div()
                        .flex_none()
                        .px(px(14.))
                        .py(px(6.))
                        .bg(gpui::rgb(0x2a1f10))
                        .text_size(px(theme::SMALL))
                        .text_color(theme::ask())
                        .child(down),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(
                        div()
                            .w(px(theme::SIDEBAR_WIDTH))
                            .flex_none()
                            .h_full()
                            .border_r_1()
                            .border_color(theme::line())
                            .child(self.sidebar.clone()),
                    )
                    .child(body),
            )
    }
}
