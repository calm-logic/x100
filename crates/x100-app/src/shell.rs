use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use crate::zoom::px;
use gpui::{
    Bounds, Context, CursorStyle, DispatchPhase, Entity, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, StyleRefinement, Subscription, Window, canvas, div,
    prelude::*, relative,
};
use x100_client::Change;
use x100_core::fold::ProjectPart;
use x100_core::id::ProjectId;

use crate::chat::{self, ChatView, StartView};
use crate::select;
use crate::session::{Link, Session, SessionEvent};
use crate::settings::DaemonSettingsView;
use crate::side::SidePanel;
use crate::sidebar::Sidebar;
use crate::tabs::MainPanel;
use crate::theme;

pub struct ProjectViews {
    pub chat: Entity<ChatView>,
    pub main: Entity<MainPanel>,
    pub side: Entity<SidePanel>,
    _main: Subscription,
    _files: Subscription,
    _side: Subscription,
}

#[derive(Debug, Clone, Copy)]
struct Pending {
    project: ProjectId,
    tab: Option<crate::tabs::Tab>,
    agent: Option<x100_core::id::AgentId>,
    review: Option<x100_core::id::TaskId>,
}

const MIN_SIDEBAR_WIDTH: f32 = 120.;
const MAX_SIDEBAR_WIDTH: f32 = 360.;
const MIN_CHAT_WIDTH: f32 = 220.;
pub const MIN_MAIN_WIDTH: f32 = 320.;

pub struct Shell {
    session: Entity<Session>,
    sidebar: Entity<Sidebar>,
    projects: HashMap<ProjectId, ProjectViews>,
    start: Option<Entity<StartView>>,
    settings: Option<Entity<DaemonSettingsView>>,
    pending: Option<Pending>,
    started: bool,
    drawn: Option<ProjectId>,
    sidebar_width: f32,
    resizing_sidebar: Rc<Cell<bool>>,
    shell_bounds: Rc<RefCell<Bounds<Pixels>>>,
    chat_share: f32,
    resizing_chat: Rc<Cell<bool>>,
    body_bounds: Rc<RefCell<Bounds<Pixels>>>,
    title: String,
    focused_lightbox: Option<gpui::EntityId>,
    _subscription: Subscription,
}

impl Shell {
    pub fn new(session: Entity<Session>, cx: &mut Context<Self>) -> Self {
        let sidebar = cx.new(|cx| Sidebar::new(session.clone(), cx));
        let subscription = cx.subscribe(&session, |this, _, event, cx| match event {
            SessionEvent::Selected => {
                this.start = None;
                cx.notify();
            }
            SessionEvent::Waiting | SessionEvent::Lightbox => cx.notify(),
            SessionEvent::Changed(Change::Project { project, changes })
                if changes.parts.contains(&ProjectPart::Chat)
                    && Some(*project) == this.session.read(cx).selected() =>
            {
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
            settings: None,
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
            focused_lightbox: None,
            _subscription: subscription,
        }
    }

    pub fn sidebar_width(&self) -> f32 {
        self.sidebar_width
    }

    fn resize_sidebar_to(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let bounds = *self.shell_bounds.borrow();
        let total_width = f32::from(bounds.size.width) / crate::zoom::level();
        let max_by_window = if total_width > 0. {
            (total_width - MIN_CHAT_WIDTH).max(MIN_SIDEBAR_WIDTH)
        } else {
            MAX_SIDEBAR_WIDTH
        };
        let max_width = MAX_SIDEBAR_WIDTH.min(max_by_window);
        let width = (f32::from(x - bounds.origin.x) / crate::zoom::level())
            .clamp(MIN_SIDEBAR_WIDTH, max_width);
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

    pub fn chat_share(&self) -> f32 {
        self.chat_share
    }

    fn resize_chat_to(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let bounds = *self.body_bounds.borrow();
        let width = f32::from(bounds.size.width);
        if width <= 0. {
            return;
        }
        let min_share = (MIN_CHAT_WIDTH * crate::zoom::level() / width).clamp(0.15, 0.5);
        let max_share = (1. - MIN_MAIN_WIDTH * crate::zoom::level() / width).clamp(min_share, 0.85);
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

    pub fn project(&self, project: ProjectId) -> Option<&ProjectViews> {
        self.projects.get(&project)
    }

    pub fn start(&self) -> Option<&Entity<StartView>> {
        self.start.as_ref()
    }

    pub fn daemon_settings(&self) -> Option<&Entity<DaemonSettingsView>> {
        self.settings.as_ref()
    }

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
        let active = window.is_window_active();
        self.session.update(cx, |s, _| s.set_active(active));
        let session = self.session.read(cx);
        let settings_open = session.settings_open();
        let selected = session.selected();
        let choosing_project = session.choosing_project && self.says(cx).is_none();
        let down = session.connection_notice();
        let instead = self.says(cx);
        self.started = self.selected_started(cx);
        let title = self.title_of(cx);
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }

        let views = selected.map(|project| {
            let session = self.session.clone();
            let views = self.projects.entry(project).or_insert_with(|| {
                let main = cx.new(|cx| MainPanel::new(session.clone(), project, cx));
                let shown = main.downgrade();
                let side = cx.new(|_| SidePanel::new(session.clone(), project, shown.clone()));
                let beside = side.downgrade();
                let closing = side.downgrade();
                let showing = side.downgrade();
                ProjectViews {
                    chat: cx.new(|cx| ChatView::new(session, project, shown, beside, window, cx)),
                    _main: cx.subscribe(&main, move |_, _, _: &crate::tabs::Opened, cx| {
                        if let Some(side) = closing.upgrade() {
                            side.update(cx, |s, cx| s.close(cx));
                        }
                    }),
                    _files: cx.subscribe(&main, move |_, _, shown: &crate::tabs::ShowFile, cx| {
                        if let Some(side) = showing.upgrade() {
                            let entry = crate::side::Entry::File(shown.0.clone());
                            side.update(cx, |s, cx| s.push(entry, cx));
                        }
                    }),
                    main,
                    _side: cx.observe(&side, |_, _, cx| cx.notify()),
                    side,
                }
            });
            (views.chat.clone(), views.main.clone(), views.side.clone())
        });
        if let (
            Some((_, main, _)),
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
                if let Some(agent) = agent {
                    m.agents().update(cx, |a, cx| a.open_agent(agent, cx));
                }
                if let Some(task) = review {
                    m.review(task, cx);
                }
            });
        }

        let lightbox = self.session.read(cx).lightbox();
        let lightbox_id = lightbox.as_ref().map(Entity::entity_id);
        if lightbox_id != self.focused_lightbox {
            if let Some(lb) = &lightbox {
                window.focus(&lb.read(cx).focus(), cx);
            }
            self.focused_lightbox = lightbox_id;
        }
        let lightbox_open = lightbox.is_some();
        let drawn = selected
            .filter(|_| self.started && !settings_open && !choosing_project && !lightbox_open);
        if drawn != self.drawn {
            if let Some(views) = self.drawn.and_then(|p| self.projects.get(&p)) {
                views.main.update(cx, |m, cx| m.hidden(cx));
                views.side.update(cx, |s, cx| s.hidden(cx));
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
                    .p(px(32.))
                    .text_size(px(theme::ROW_TEXT))
                    .text_color(theme::muted())
                    .child(div().max_w(px(560.)).child(select::text(text))),
            ),
            Some((_, main, _))
                if choosing_project && main.read(cx).open_tab() == crate::tabs::Tab::Preview =>
            {
                body
            }
            None => body,
            Some((chat, _, _)) if !self.started => {
                body.child(chat.cached(StyleRefinement::default().size_full()))
            }
            Some((chat, main, side)) => {
                let share = self.chat_share;
                let slot = if side.read(cx).is_open() {
                    div()
                        .debug_selector(|| "side-slot".into())
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(side.clone())
                } else {
                    div()
                        .debug_selector(|| "main-panel".into())
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(main.clone())
                };
                body.child(
                    div()
                        .debug_selector(|| "chat-panel".into())
                        .h_full()
                        .w(relative(share))
                        .flex_none()
                        .child(chat.cached(StyleRefinement::default().size_full())),
                )
                .child(slot)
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
                .child(
                    div()
                        .id("chat-resize-handle")
                        .debug_selector(|| "chat-resize-handle".into())
                        .group("chat-resize")
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(relative(share))
                        .ml(px(-4.))
                        .w(px(8.))
                        .cursor(CursorStyle::ResizeColumn)
                        .flex()
                        .justify_center()
                        .on_mouse_down(MouseButton::Left, cx.listener(Self::on_divider_down))
                        .child(
                            div()
                                .w(px(2.))
                                .h_full()
                                .when(is_resizing, |d| d.bg(theme::muted()))
                                .group_hover("chat-resize", |s| s.bg(gpui::rgba(0xffffff44))),
                        ),
                )
            }
        };

        let picker = choosing_project.then(|| {
            let session = self.session.clone();
            self.start
                .get_or_insert_with(|| cx.new(|cx| StartView::new(session, window, cx)))
                .clone()
        });
        let modal = settings_open.then(|| {
            let session = self.session.clone();
            self.settings
                .get_or_insert_with(|| cx.new(|cx| DaemonSettingsView::new(session, shell, cx)))
                .clone()
        });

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
                            .px(px(14.))
                            .py(px(6.))
                            .bg(gpui::rgb(0x2a1f10))
                            .text_size(px(theme::SMALL))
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
                                .w(px(sidebar_width))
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
                        .child(
                            div()
                                .id("sidebar-resize-handle")
                                .debug_selector(|| "sidebar-resize-handle".into())
                                .group("sidebar-resize")
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left(px(sidebar_width - 4.))
                                .w(px(8.))
                                .cursor(CursorStyle::ResizeColumn)
                                .flex()
                                .justify_center()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(Self::on_sidebar_divider_down),
                                )
                                .child(
                                    div()
                                        .w(px(2.))
                                        .h_full()
                                        .when(is_resizing_sidebar, |d| d.bg(theme::muted()))
                                        .group_hover("sidebar-resize", |s| {
                                            s.bg(gpui::rgba(0xffffff44))
                                        }),
                                ),
                        ),
                )
                .when_some(modal, |d, modal| d.child(modal))
                .when_some(picker, |d, picker| d.child(picker))
                .when_some(lightbox, |d, lightbox| d.child(lightbox)),
        )
    }
}

impl Shell {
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
