//! The window's root: the projects sidebar, the chat with the selected project's CEO, and the
//! main panel. Before a project's first message the main panel is hidden and the chat fills the
//! rest of the window. With no project selected, a new one is being started: the CEO and the box
//! for its first message.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    Bounds, Context, CursorStyle, DispatchPhase, Entity, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, StyleRefinement, Subscription, Window, canvas, div,
    prelude::*, relative,
};
use x100_client::Change;
use x100_core::fold::ProjectPart;
use x100_core::id::ProjectId;

use crate::chat::{self, ChatView, StartView};
use crate::needs::NeedsView;
use crate::select;
use crate::session::{Aside, Link, Session, SessionEvent};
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

/// Narrowest width the sidebar, chat panel and main panel can be dragged to, in pixels.
const MIN_SIDEBAR_WIDTH: f32 = 120.;
const MAX_SIDEBAR_WIDTH: f32 = 360.;
const MIN_CHAT_WIDTH: f32 = 220.;
const MIN_MAIN_WIDTH: f32 = 320.;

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
    /// The evidence viewer, made the first time something opens in it and kept while it is open.
    viewer: Option<crate::viewer::View>,
    /// What to show once the project's views are drawn.
    pending: Option<Pending>,
    /// Whether the selected project had its first message when last drawn.
    started: bool,
    /// The project whose main panel was last drawn.
    drawn: Option<ProjectId>,
    /// Width of the left projects sidebar, in pixels.
    sidebar_width: f32,
    resizing_sidebar: Rc<Cell<bool>>,
    shell_bounds: Rc<RefCell<Bounds<Pixels>>>,
    /// Fraction of the area beside the sidebar given to the chat panel.
    chat_share: f32,
    resizing_chat: Rc<Cell<bool>>,
    body_bounds: Rc<RefCell<Bounds<Pixels>>>,
    title: String,
    _subscription: Subscription,
}

impl Shell {
    pub fn new(session: Entity<Session>, cx: &mut Context<Self>) -> Self {
        let sidebar = cx.new(|cx| Sidebar::new(session.clone(), cx));
        let subscription = cx.subscribe(&session, |this, _, event, cx| match event {
            SessionEvent::Selected
            | SessionEvent::Needs
            | SessionEvent::Waiting
            | SessionEvent::Viewer => cx.notify(),
            SessionEvent::Changed(Change::Project { project, changes })
                if changes.parts.contains(&ProjectPart::Chat)
                    && Some(*project) == this.session.read(cx).selected() =>
            {
                // The first message opens the main panel, and a name changes the title.
                if this.started != this.selected_started(cx) || this.title != this.title_of(cx) {
                    cx.notify();
                }
            }
            SessionEvent::Changed(Change::Daemon(_) | Change::Reset) => {
                let alive: std::collections::HashSet<ProjectId> = this
                    .session
                    .read(cx)
                    .client()
                    .with_state(|s| s.daemon.projects().map(|(id, _)| id).collect());
                this.projects.retain(|id, _| alive.contains(id));
                cx.notify();
            }
            SessionEvent::Changed(Change::Connection { .. }) => cx.notify(),
            _ => {}
        });
        Self {
            session,
            sidebar,
            projects: HashMap::new(),
            start: None,
            needs: None,
            settings: None,
            viewer: None,
            pending: None,
            started: false,
            drawn: None,
            sidebar_width: theme::SIDEBAR_WIDTH,
            resizing_sidebar: Rc::new(Cell::new(false)),
            shell_bounds: Rc::new(RefCell::new(Bounds::default())),
            chat_share: theme::CHAT_SHARE,
            resizing_chat: Rc::new(Cell::new(false)),
            body_bounds: Rc::new(RefCell::new(Bounds::default())),
            title: String::new(),
            _subscription: subscription,
        }
    }

    /// Current width of the left projects sidebar, in pixels.
    pub fn sidebar_width(&self) -> f32 {
        self.sidebar_width
    }

    fn resize_sidebar_to(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let bounds = *self.shell_bounds.borrow();
        let total_width = f32::from(bounds.size.width);
        let max_by_window = if total_width > 0. {
            (total_width - MIN_CHAT_WIDTH).max(MIN_SIDEBAR_WIDTH)
        } else {
            MAX_SIDEBAR_WIDTH
        };
        let max_width = MAX_SIDEBAR_WIDTH.min(max_by_window);
        let width = f32::from(x - bounds.origin.x).clamp(MIN_SIDEBAR_WIDTH, max_width);
        if (width - self.sidebar_width).abs() > 0.25 {
            self.sidebar_width = width;
            cx.notify();
        }
    }

    fn on_sidebar_divider_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        select::clear(window, cx);
        cx.stop_propagation();
        if event.click_count >= 2 {
            self.resizing_sidebar.set(false);
            self.sidebar_width = theme::SIDEBAR_WIDTH;
            cx.notify();
            return;
        }
        self.resizing_sidebar.set(true);
        self.resize_sidebar_to(event.position.x, cx);
        cx.notify();
    }

    /// Fraction of the area beside the sidebar currently given to the chat panel.
    pub fn chat_share(&self) -> f32 {
        self.chat_share
    }

    fn resize_chat_to(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let bounds = *self.body_bounds.borrow();
        let width = f32::from(bounds.size.width);
        if width <= 0. {
            return;
        }
        let min_share = (MIN_CHAT_WIDTH / width).clamp(0.15, 0.5);
        let max_share = (1. - MIN_MAIN_WIDTH / width).clamp(min_share, 0.85);
        let share = (f32::from(x - bounds.origin.x) / width).clamp(min_share, max_share);
        if (share - self.chat_share).abs() > 1e-4 {
            self.chat_share = share;
            cx.notify();
        }
    }

    fn on_divider_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        select::clear(window, cx);
        cx.stop_propagation();
        if event.click_count >= 2 {
            self.resizing_chat.set(false);
            self.chat_share = theme::CHAT_SHARE;
            cx.notify();
            return;
        }
        self.resizing_chat.set(true);
        self.resize_chat_to(event.position.x, cx);
        cx.notify();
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
        let settings_open = session.settings_open();
        let viewing = session.viewing().is_some();
        let selected = session.selected();
        let down = session.connection_notice();
        let instead = self.says(cx);
        self.started = self.selected_started(cx);
        let title = self.title_of(cx);
        // Told to the platform only when it changes: this runs on every frame.
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }

        let views = selected.map(|project| {
            let session = self.session.clone();
            let views = self.projects.entry(project).or_insert_with(|| {
                let main = cx.new(|cx| MainPanel::new(session.clone(), project, cx));
                let shown = main.downgrade();
                ProjectViews {
                    chat: cx.new(|cx| ChatView::new(session, project, shown, window, cx)),
                    main,
                }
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
        let drawn = selected.filter(|_| self.started && aside.is_none() && !settings_open);
        if drawn != self.drawn {
            if let Some(views) = self.drawn.and_then(|p| self.projects.get(&p)) {
                views.main.update(cx, |m, cx| m.hidden(cx));
            }
            if drawn.is_none() {
                self.resizing_chat.set(false);
            }
            self.drawn = drawn;
        }

        let body = div().relative().flex_1().min_w_0().h_full().flex();
        let shell = cx.entity().downgrade();
        let body_bounds = self.body_bounds.clone();
        let resizing_chat = self.resizing_chat.clone();
        let is_resizing = resizing_chat.get();
        let shell_entity = cx.entity();
        let body = match views {
            _ if let Some(text) = instead => body.child(
                div()
                    .debug_selector(|| "instead-of-projects".into())
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p(crate::theme::px(32.))
                    .text_size(crate::theme::px(theme::ROW_TEXT))
                    .text_color(theme::muted())
                    .child(
                        div()
                            .max_w(crate::theme::px(560.))
                            .child(select::text(text)),
                    ),
            ),
            _ if aside == Some(Aside::Needs) => {
                let session = self.session.clone();
                let needs = self
                    .needs
                    .get_or_insert_with(|| cx.new(|cx| NeedsView::new(session, shell.clone(), cx)));
                body.child(needs.clone())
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
            Some((chat, main)) => {
                let share = self.chat_share;
                body.child(
                    div()
                        .debug_selector(|| "chat-panel".into())
                        .h_full()
                        .w(relative(share))
                        .flex_none()
                        .child(chat.cached(StyleRefinement::default().size_full())),
                )
                .child(
                    div()
                        .debug_selector(|| "main-panel".into())
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(main),
                )
                // Records the split container's bounds and tracks pointer drags across the whole
                // window. Listeners stay attached while the split view is shown so fast drags that
                // move before the next paint are never dropped.
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, (), window, _| {
                            *body_bounds.borrow_mut() = bounds;
                            let entity = shell_entity.clone();
                            let active = resizing_chat.clone();
                            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                                if phase != DispatchPhase::Bubble || !active.get() {
                                    return;
                                }
                                if event.pressed_button == Some(MouseButton::Left) {
                                    entity.update(cx, |this, cx| {
                                        this.resize_chat_to(event.position.x, cx);
                                    });
                                } else {
                                    active.set(false);
                                    entity.update(cx, |_, cx| cx.notify());
                                }
                            });
                            let entity = shell_entity.clone();
                            let active = resizing_chat.clone();
                            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                                if phase == DispatchPhase::Bubble
                                    && event.button == MouseButton::Left
                                    && active.replace(false)
                                {
                                    entity.update(cx, |_, cx| cx.notify());
                                }
                            });
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
                // Invisible 8px hit strip straddling the 1px hairline between chat and main so it
                // is easy to grab without adding visual clutter.
                .child(
                    div()
                        .id("chat-resize-handle")
                        .debug_selector(|| "chat-resize-handle".into())
                        .group("chat-resize")
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(relative(share))
                        .ml(crate::theme::px(-4.))
                        .w(crate::theme::px(8.))
                        .cursor(CursorStyle::ResizeColumn)
                        .flex()
                        .justify_center()
                        .on_mouse_down(MouseButton::Left, cx.listener(Self::on_divider_down))
                        .child(
                            div()
                                .w(crate::theme::px(2.))
                                .h_full()
                                .when(is_resizing, |d| d.bg(theme::muted()))
                                .group_hover("chat-resize", |s| s.bg(gpui::rgba(0xffffff44))),
                        ),
                )
            }
        };

        let modal = settings_open.then(|| {
            let session = self.session.clone();
            self.settings
                .get_or_insert_with(|| cx.new(|cx| DaemonSettingsView::new(session, shell, cx)))
                .clone()
        });

        // The evidence viewer is made when something opens in it, and takes the keyboard then.
        let fresh = viewing && self.viewer.is_none();
        let viewer = viewing.then(|| {
            let session = self.session.clone();
            self.viewer
                .get_or_insert_with(|| cx.new(|cx| crate::viewer::FullScreen::new(session, cx)))
                .clone()
        });
        if !viewing {
            self.viewer = None;
        }
        if fresh && let Some(v) = &viewer {
            let handle = v.read(cx).focus_handle();
            window.focus(&handle, cx);
        }

        let sidebar_width = self.sidebar_width;
        let shell_bounds = self.shell_bounds.clone();
        let resizing_sidebar = self.resizing_sidebar.clone();
        let is_resizing_sidebar = resizing_sidebar.get();
        let sidebar_entity = cx.entity();

        select::scope(
            div()
                .relative()
                .size_full()
                .flex()
                .flex_col()
                .bg(theme::bg())
                .text_color(theme::text())
                .font_family(theme::FONT)
                .when_some(down, |d, down| {
                    d.child(
                        div()
                            .debug_selector(|| "connection-notice".into())
                            .flex_none()
                            .px(crate::theme::px(14.))
                            .py(crate::theme::px(6.))
                            .bg(gpui::rgb(0x2a1f10))
                            .text_size(crate::theme::px(theme::SMALL))
                            .text_color(theme::ask())
                            .child(select::text(down)),
                    )
                })
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .child(
                            div()
                                .debug_selector(|| "sidebar-panel".into())
                                .w(crate::theme::px(sidebar_width))
                                .flex_none()
                                .h_full()
                                .child(self.sidebar.clone()),
                        )
                        .child(body)
                        .child(
                            canvas(
                                |_, _, _| (),
                                move |bounds, (), window, _| {
                                    *shell_bounds.borrow_mut() = bounds;
                                    let entity = sidebar_entity.clone();
                                    let active = resizing_sidebar.clone();
                                    window.on_mouse_event(
                                        move |event: &MouseMoveEvent, phase, _, cx| {
                                            if phase != DispatchPhase::Bubble || !active.get() {
                                                return;
                                            }
                                            if event.pressed_button == Some(MouseButton::Left) {
                                                entity.update(cx, |this, cx| {
                                                    this.resize_sidebar_to(event.position.x, cx);
                                                });
                                            } else {
                                                active.set(false);
                                                entity.update(cx, |_, cx| cx.notify());
                                            }
                                        },
                                    );
                                    let entity = sidebar_entity.clone();
                                    let active = resizing_sidebar.clone();
                                    window.on_mouse_event(
                                        move |event: &MouseUpEvent, phase, _, cx| {
                                            if phase == DispatchPhase::Bubble
                                                && event.button == MouseButton::Left
                                                && active.replace(false)
                                            {
                                                entity.update(cx, |_, cx| cx.notify());
                                            }
                                        },
                                    );
                                },
                            )
                            .absolute()
                            .inset_0(),
                        )
                        // Invisible 8px hit strip between the sidebar and the chat/body area so
                        // resizing stays borderless at rest and highlights subtly on hover/drag.
                        .child(
                            div()
                                .id("sidebar-resize-handle")
                                .debug_selector(|| "sidebar-resize-handle".into())
                                .group("sidebar-resize")
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left(crate::theme::px(sidebar_width - 4.))
                                .w(crate::theme::px(8.))
                                .cursor(CursorStyle::ResizeColumn)
                                .flex()
                                .justify_center()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(Self::on_sidebar_divider_down),
                                )
                                .child(
                                    div()
                                        .w(crate::theme::px(2.))
                                        .h_full()
                                        .when(is_resizing_sidebar, |d| d.bg(theme::muted()))
                                        .group_hover("sidebar-resize", |s| {
                                            s.bg(gpui::rgba(0xffffff44))
                                        }),
                                ),
                        ),
                )
                .when_some(modal, |d, modal| d.child(modal))
                .when_some(viewer, |d, viewer| d.child(viewer)),
        )
    }
}

impl Shell {
    /// What the main area says in place of the projects, while there are none to show yet: the
    /// daemon has not answered, or the first connection failed.
    pub fn says(&self, cx: &gpui::App) -> Option<gpui::SharedString> {
        let session = self.session.read(cx);
        match session.link() {
            Link::Connecting => Some(match session.waiting_for() {
                Some(waiting) => waiting.says().into(),
                None => x100_client::words::Connecting::START.into(),
            }),
            Link::Failed(why) => Some(why.clone()),
            Link::Up | Link::Down => None,
        }
    }
}
