use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use crate::zoom::px;
use gpui::{
    Bounds, Context, CursorStyle, DispatchPhase, Div, Entity, EntityId, FocusHandle, Focusable,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Role,
    StyleRefinement, Subscription, Window, canvas, div, prelude::*, relative,
};
use x100_client::Change;
use x100_core::fold::ProjectPart;
use x100_core::id::ProjectId;

use crate::chat::{self, ChatView, StartView};
use crate::select;
use crate::session::{Link, Session, SessionEvent};
use crate::settings::DaemonSettingsView;
use crate::side::SidePanel;
use crate::sidebar::{ProjectOpened, Sidebar};
use crate::tabs::MainPanel;
use crate::{theme, widgets};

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

struct Modal {
    view: EntityId,
    root: FocusHandle,
    first: FocusHandle,
}

const MIN_SIDEBAR_WIDTH: f32 = 120.;
const MAX_SIDEBAR_WIDTH: f32 = 360.;
const MIN_CHAT_WIDTH: f32 = 220.;
pub const MIN_MAIN_WIDTH: f32 = 320.;
const MIN_SPLIT_WIDTH: f32 = theme::SIDEBAR_WIDTH + MIN_CHAT_WIDTH + MIN_MAIN_WIDTH;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Pane {
    Projects,
    #[default]
    Lead,
    Main,
}

#[derive(Clone, Copy)]
enum Divider {
    Sidebar,
    Chat,
}

fn sidebar_limit(width: f32) -> f32 {
    (width - MIN_CHAT_WIDTH - MIN_MAIN_WIDTH).clamp(MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH)
}

fn chat_limits(width: f32) -> (f32, f32) {
    let min = (MIN_CHAT_WIDTH / width).max(0.15);
    let max = (1. - MIN_MAIN_WIDTH / width).clamp(min, 0.85);
    (min, max)
}

pub struct Shell {
    session: Entity<Session>,
    sidebar: Entity<Sidebar>,
    projects: HashMap<ProjectId, ProjectViews>,
    start: Option<Entity<StartView>>,
    settings: Option<Entity<DaemonSettingsView>>,
    pending: Option<Pending>,
    started: bool,
    drawn: Option<ProjectId>,
    selected: Option<ProjectId>,
    focus_project: Option<ProjectId>,
    pane: Pane,
    compact: bool,
    lead_focus: FocusHandle,
    main_focus: FocusHandle,
    pane_controls: [FocusHandle; 3],
    sidebar_width: f32,
    resizing_sidebar: Rc<Cell<bool>>,
    shell_bounds: Rc<RefCell<Bounds<Pixels>>>,
    chat_share: f32,
    resizing_chat: Rc<Cell<bool>>,
    body_bounds: Rc<RefCell<Bounds<Pixels>>>,
    title: String,
    focused_modal: Option<EntityId>,
    _subscription: Subscription,
    _project_opened: Subscription,
}

impl Shell {
    pub fn new(session: Entity<Session>, cx: &mut Context<Self>) -> Self {
        let sidebar = cx.new(|cx| Sidebar::new(session.clone(), cx));
        let project_opened = cx.subscribe(&sidebar, |this, _, event: &ProjectOpened, cx| {
            if Some(event.0) == this.session.read(cx).selected() {
                this.pane = Pane::Lead;
                this.focus_project = Some(event.0);
                cx.notify();
            }
        });
        let subscription = cx.subscribe(&session, |this, _, event, cx| match event {
            SessionEvent::Selected => {
                let selected = this.session.read(cx).selected();
                if selected != this.selected {
                    this.selected = selected;
                    this.pane = Pane::Lead;
                }
                this.start = None;
                cx.notify();
            }
            SessionEvent::Stack(project, _) | SessionEvent::Reveal(project)
                if Some(*project) == this.session.read(cx).selected() =>
            {
                this.pane = Pane::Lead;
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
        let selected = session.read(cx).selected();
        Self {
            session,
            sidebar,
            projects: HashMap::new(),
            start: None,
            settings: None,
            pending: None,
            started: false,
            drawn: None,
            selected,
            focus_project: None,
            pane: Pane::Lead,
            compact: false,
            lead_focus: cx.focus_handle(),
            main_focus: cx.focus_handle(),
            pane_controls: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            sidebar_width: theme::SIDEBAR_WIDTH,
            resizing_sidebar: Rc::new(Cell::new(false)),
            shell_bounds: Rc::new(RefCell::new(Bounds::default())),
            chat_share: theme::CHAT_SHARE,
            resizing_chat: Rc::new(Cell::new(false)),
            body_bounds: Rc::new(RefCell::new(Bounds::default())),
            title: String::new(),
            focused_modal: None,
            _subscription: subscription,
            _project_opened: project_opened,
        }
    }

    pub fn sidebar_width(&self) -> f32 {
        self.sidebar_width
    }

    fn resize_sidebar_to(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let bounds = *self.shell_bounds.borrow();
        let total_width = f32::from(bounds.size.width) / crate::zoom::level();
        let width = (f32::from(x - bounds.origin.x) / crate::zoom::level())
            .clamp(MIN_SIDEBAR_WIDTH, sidebar_limit(total_width));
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
        if width < f32::from(px(MIN_CHAT_WIDTH + MIN_MAIN_WIDTH)) {
            return;
        }
        let (min_share, max_share) = chat_limits(width / crate::zoom::level());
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

    fn divider(&self, panel: Div, divider: Divider, left: gpui::Length, cx: &Context<Self>) -> Div {
        let (id, bounds, active) = match divider {
            Divider::Sidebar => (
                "sidebar-resize-handle",
                self.shell_bounds.clone(),
                self.resizing_sidebar.clone(),
            ),
            Divider::Chat => (
                "chat-resize-handle",
                self.body_bounds.clone(),
                self.resizing_chat.clone(),
            ),
        };
        let dragging = active.get();
        let entity = cx.entity();
        panel
            .child(
                canvas(
                    |_, _, _| (),
                    move |area, (), window, _| {
                        *bounds.borrow_mut() = area;
                        let shell = entity.clone();
                        let resizing = active.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                            if phase != DispatchPhase::Bubble || !resizing.get() {
                                return;
                            }
                            shell.update(cx, |this, cx| {
                                if event.pressed_button == Some(MouseButton::Left) {
                                    match divider {
                                        Divider::Sidebar => {
                                            this.resize_sidebar_to(event.position.x, cx)
                                        }
                                        Divider::Chat => this.resize_chat_to(event.position.x, cx),
                                    }
                                } else {
                                    resizing.set(false);
                                    cx.notify();
                                }
                            });
                        });
                        let shell = entity.clone();
                        let resizing = active.clone();
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                            if phase == DispatchPhase::Bubble
                                && event.button == MouseButton::Left
                                && resizing.replace(false)
                            {
                                shell.update(cx, |_, cx| cx.notify());
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
            .child(
                div()
                    .id(id)
                    .debug_selector(move || id.into())
                    .group(id)
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(left)
                    .ml(px(-4.))
                    .w(px(8.))
                    .cursor(CursorStyle::ResizeColumn)
                    .flex()
                    .justify_center()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event, window, cx| match divider {
                            Divider::Sidebar => this.on_sidebar_divider_down(event, window, cx),
                            Divider::Chat => this.on_divider_down(event, window, cx),
                        }),
                    )
                    .child(
                        div()
                            .w(px(2.))
                            .h_full()
                            .when(dragging, |d| d.bg(theme::muted()))
                            .group_hover(id, |s| s.bg(gpui::rgba(0xffffff44))),
                    ),
            )
    }

    fn compact_controls(&self, pane: Pane, selected: bool, cx: &Context<Self>) -> Div {
        div()
            .debug_selector(|| "compact-panes".into())
            .flex()
            .flex_none()
            .gap(px(4.))
            .px(px(10.))
            .py(px(4.))
            .children(
                [
                    (Pane::Projects, "pane-projects", "Projects", true),
                    (Pane::Lead, "pane-lead", "Lead", selected),
                    (Pane::Main, "pane-tabs", "Tabs", self.started),
                ]
                .into_iter()
                .zip(&self.pane_controls)
                .filter(|((_, _, _, visible), _)| *visible)
                .map(|((target, id, text, _), focus)| {
                    widgets::segment(id, text, target == pane)
                        .debug_selector(move || id.into())
                        .role(Role::Button)
                        .aria_label(text)
                        .track_focus(focus)
                        .when(target == pane, |d| d.bg(theme::selected()))
                        .focus(|s| s.bg(theme::hover()))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.pane = target;
                            if target == Pane::Lead
                                && let Some(views) =
                                    this.selected.and_then(|p| this.projects.get(&p))
                            {
                                views.chat.read(cx).composer().clone().update(cx, |c, cx| {
                                    c.focus(window, cx);
                                });
                            }
                            cx.notify();
                        }))
                }),
            )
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
        let width = f32::from(window.viewport_size().width) / crate::zoom::level();
        let compact = width < MIN_SPLIT_WIDTH;
        let leaving_compact = self.compact && !compact;
        if compact && !self.compact {
            if self.lead_focus.contains_focused(window, cx) {
                self.pane = Pane::Lead;
            } else if self.main_focus.contains_focused(window, cx) {
                self.pane = Pane::Main;
            }
        }
        self.compact = compact;
        if compact {
            self.resizing_sidebar.set(false);
            self.resizing_chat.set(false);
        }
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
                    _main: cx.subscribe(&main, move |this, _, _: &crate::tabs::Opened, cx| {
                        if let Some(side) = closing.upgrade() {
                            side.update(cx, |s, cx| s.close(cx));
                        }
                        this.reveal_main(project, cx);
                    }),
                    _files: cx.subscribe(&main, move |_, _, shown: &crate::tabs::ShowFile, cx| {
                        if let Some(side) = showing.upgrade() {
                            let entry = crate::side::Entry::File(shown.0.clone());
                            side.update(cx, |s, cx| s.push(entry, cx));
                        }
                    }),
                    main,
                    _side: cx.observe(&side, move |this, side, cx| {
                        if side.read(cx).is_open() {
                            this.reveal_main(project, cx);
                        }
                        cx.notify();
                    }),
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
            if self.started && (tab.is_some() || agent.is_some() || review.is_some()) {
                self.pane = Pane::Main;
            }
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

        let pane = match (selected, self.started, self.pane) {
            (None, _, _) => Pane::Projects,
            (Some(_), false, Pane::Main) => Pane::Lead,
            _ => self.pane,
        };
        let show_sidebar = !compact || (pane == Pane::Projects && instead.is_none());
        let show_lead = !compact || pane == Pane::Lead;
        let show_main = !compact || pane == Pane::Main;
        let focus_project = self
            .focus_project
            .take()
            .is_some_and(|p| compact && Some(p) == selected);
        let restore_focus =
            leaving_compact && self.pane_controls.iter().any(|f| f.is_focused(window));
        if restore_focus && pane == Pane::Main {
            window.focus(&self.main_focus, cx);
        } else if show_lead
            && (focus_project || restore_focus)
            && let Some((chat, _, _)) = &views
        {
            chat.read(cx)
                .composer()
                .clone()
                .update(cx, |c, cx| c.focus(window, cx));
        }

        let lightbox = self.session.read(cx).lightbox();
        let lightbox_open = lightbox.is_some();
        let drawn = selected.filter(|_| {
            self.started && show_main && !settings_open && !choosing_project && !lightbox_open
        });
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
        let sidebar_width = self.sidebar_width.min(sidebar_limit(width));
        let shell = cx.entity().downgrade();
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
            _ if !show_lead && !show_main => body,
            None => body,
            Some((chat, _, _)) if !self.started => body
                .track_focus(&self.lead_focus)
                .child(chat.cached(StyleRefinement::default().size_full())),
            Some((chat, main, side)) => {
                let share = if compact {
                    1.
                } else {
                    let (min, max) = chat_limits(width - sidebar_width);
                    self.chat_share.clamp(min, max)
                };
                let slot = if side.read(cx).is_open() {
                    div()
                        .debug_selector(|| "side-slot".into())
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .track_focus(&self.main_focus)
                        .child(side.clone())
                } else {
                    div()
                        .debug_selector(|| "main-panel".into())
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .track_focus(&self.main_focus)
                        .child(main.clone())
                };
                body.when(show_lead, |body| {
                    body.child(
                        div()
                            .debug_selector(|| "chat-panel".into())
                            .h_full()
                            .w(relative(share))
                            .flex_none()
                            .track_focus(&self.lead_focus)
                            .child(chat.cached(StyleRefinement::default().size_full())),
                    )
                })
                .when(show_main, |body| body.child(slot))
                .when(!compact, |body| {
                    self.divider(body, Divider::Chat, relative(share).into(), cx)
                })
            }
        };

        let picker = choosing_project.then(|| {
            let session = self.session.clone();
            self.start
                .get_or_insert_with(|| cx.new(|cx| StartView::new(session, cx)))
                .clone()
        });
        let modal = settings_open.then(|| {
            let session = self.session.clone();
            self.settings
                .get_or_insert_with(|| cx.new(|cx| DaemonSettingsView::new(session, shell, cx)))
                .clone()
        });
        let top = if let Some(lightbox) = &lightbox {
            let root = lightbox.read(cx).focus();
            Some(Modal {
                view: lightbox.entity_id(),
                first: root.clone(),
                root,
            })
        } else if let Some(picker) = &picker {
            Some(Modal {
                view: picker.entity_id(),
                first: picker.focus_handle(cx),
                root: picker.read(cx).root(),
            })
        } else {
            modal.as_ref().map(|settings| Modal {
                view: settings.entity_id(),
                first: settings.focus_handle(cx),
                root: settings.focus_handle(cx),
            })
        };
        self.keep_focus_in(top, window, cx);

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
                .when(compact, |d| {
                    d.child(self.compact_controls(pane, selected.is_some(), cx))
                })
                .when(
                    compact && !settings_open && !choosing_project && !lightbox_open,
                    |d| {
                        d.on_key_down(|event: &KeyDownEvent, window, cx| {
                            let mut modifiers = event.keystroke.modifiers;
                            modifiers.shift = false;
                            if event.keystroke.key == "tab" && !modifiers.modified() {
                                if event.keystroke.modifiers.shift {
                                    window.focus_prev(cx);
                                } else {
                                    window.focus_next(cx);
                                }
                                cx.stop_propagation();
                            }
                        })
                    },
                )
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .when(show_sidebar, |d| {
                            d.child(
                                div()
                                    .debug_selector(|| "sidebar-panel".into())
                                    .when(compact, |d| d.w_full())
                                    .when(!compact, |d| d.w(px(sidebar_width)))
                                    .flex_none()
                                    .h_full()
                                    .child(self.sidebar.clone()),
                            )
                        })
                        .when(!compact || !show_sidebar, |d| d.child(body))
                        .when(!compact, |d| {
                            self.divider(d, Divider::Sidebar, px(sidebar_width).into(), cx)
                        }),
                )
                .when_some(modal, |d, modal| d.child(modal))
                .when_some(picker, |d, picker| d.child(picker))
                .when_some(lightbox, |d, lightbox| d.child(lightbox)),
        )
    }
}

impl Shell {
    fn keep_focus_in(&mut self, top: Option<Modal>, window: &mut Window, cx: &mut Context<Self>) {
        let before = std::mem::replace(&mut self.focused_modal, top.as_ref().map(|m| m.view));
        let Some(Modal { view, root, first }) = top else {
            return;
        };
        let outside = window
            .focused(cx)
            .is_none_or(|f| f.is_rendered(window) && !root.contains(&f, window));
        if before != Some(view) || outside {
            window.focus(&first, cx);
        }
    }

    fn reveal_main(&mut self, project: ProjectId, cx: &mut Context<Self>) {
        if self.started
            && Some(project) == self.session.read(cx).selected()
            && self.pane != Pane::Main
        {
            self.pane = Pane::Main;
            cx.notify();
        }
    }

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
