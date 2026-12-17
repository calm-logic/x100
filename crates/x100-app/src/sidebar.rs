mod menu;
use crate::zoom::px;
use gpui::{
    AnyElement, Bounds, Context, Entity, EventEmitter, FontWeight, PathBuilder, Pixels,
    ScrollHandle, SharedString, Subscription, Window, canvas, div, point, prelude::*,
};
use x100_client::Change;
use x100_core::fold::{ProjectPart, ProjectState};
use x100_core::id::ProjectId;
use x100_core::message::ChatTarget;

use crate::chat::icons;
use crate::select;
use crate::session::{Session, SessionEvent};
use crate::status::Status;
use crate::{theme, widgets, words};

fn settings_icon() -> impl IntoElement {
    div().flex_none().size(px(20.)).child(
        canvas(
            |_, _, _| (),
            |bounds: Bounds<Pixels>, (), window, _| {
                let s = f32::from(bounds.size.width.min(bounds.size.height));
                let cx = f32::from(bounds.origin.x) + s * 0.5;
                let cy = f32::from(bounds.origin.y) + s * 0.5;
                let colour = theme::text();
                let stroke = px(1.6);

                let r_inner = s * 0.15;
                let inner_pts: Vec<_> = (0..16)
                    .map(|i| {
                        let a = i as f32 * std::f32::consts::TAU / 16.;
                        point(
                            gpui::px(cx + r_inner * a.cos()),
                            gpui::px(cy + r_inner * a.sin()),
                        )
                    })
                    .collect();
                let mut inner = PathBuilder::stroke(stroke);
                inner.add_polygon(&inner_pts, true);
                if let Ok(path) = inner.build() {
                    window.paint_path(path, colour);
                }

                let r_body = s * 0.31;
                let body_pts: Vec<_> = (0..24)
                    .map(|i| {
                        let a = i as f32 * std::f32::consts::TAU / 24.;
                        point(
                            gpui::px(cx + r_body * a.cos()),
                            gpui::px(cy + r_body * a.sin()),
                        )
                    })
                    .collect();
                let mut body = PathBuilder::stroke(stroke);
                body.add_polygon(&body_pts, true);
                if let Ok(path) = body.build() {
                    window.paint_path(path, colour);
                }

                let r_tip = s * 0.44;
                for i in 0..8 {
                    let a = i as f32 * std::f32::consts::FRAC_PI_4;
                    let mut tooth = PathBuilder::stroke(px(1.6));
                    tooth.move_to(point(
                        gpui::px(cx + r_body * a.cos()),
                        gpui::px(cy + r_body * a.sin()),
                    ));
                    tooth.line_to(point(
                        gpui::px(cx + r_tip * a.cos()),
                        gpui::px(cy + r_tip * a.sin()),
                    ));
                    if let Ok(path) = tooth.build() {
                        window.paint_path(path, colour);
                    }
                }
            },
        )
        .size_full(),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectLine {
    pub id: ProjectId,
    pub name: String,
    pub agents: usize,
    pub paused: bool,
    pub archived: bool,
    pub open: usize,
    pub status: Status,
    pub conversations: Vec<ConversationLine>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationLine {
    pub target: ChatTarget,
    pub title: String,
    pub active: bool,
}

impl ConversationLine {
    fn key(&self) -> String {
        match self.target {
            ChatTarget::Primary => "primary".into(),
            ChatTarget::New => "new".into(),
            ChatTarget::Thread(first) => first.to_string(),
        }
    }
}

fn conversations(p: &ProjectState, active: ChatTarget) -> Vec<ConversationLine> {
    let line = |target, title| ConversationLine {
        target,
        title,
        active: target == active,
    };
    let draft = (active == ChatTarget::New).then(|| line(active, "New conversation".into()));
    p.conversations()
        .into_iter()
        .map(|c| line(c.target, c.title))
        .chain(draft)
        .collect()
}

pub struct Sidebar {
    session: Entity<Session>,
    show_archive: bool,
    menu: Option<menu::Menu>,
    scroll: ScrollHandle,
    expanded: std::collections::HashSet<(ProjectId, ChatTarget)>,
    _native: Subscription,
    _subscription: Subscription,
}

pub struct ProjectOpened(pub ProjectId, pub Option<x100_core::thread::ThreadKey>);

impl EventEmitter<ProjectOpened> for Sidebar {}

impl Sidebar {
    pub fn new(session: Entity<Session>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |_, _, event, cx| {
            let ours = match event {
                SessionEvent::Changed(Change::Project { changes, .. }) => {
                    changes.parts.contains(&ProjectPart::Sidebar)
                        || changes.parts.contains(&ProjectPart::Team)
                        || changes.parts.contains(&ProjectPart::Chat)
                }
                SessionEvent::Changed(_)
                | SessionEvent::Selected
                | SessionEvent::ConversationBegun
                | SessionEvent::Open => true,
                SessionEvent::Preview
                | SessionEvent::Waiting
                | SessionEvent::Stack(..)
                | SessionEvent::Reveal(_)
                | SessionEvent::FilesMoved(_)
                | SessionEvent::Lightbox
                | SessionEvent::FocusLead(_) => false,
            };
            if ours {
                cx.notify();
            }
        });
        Self {
            session: session.clone(),
            show_archive: false,
            menu: None,
            scroll: ScrollHandle::new(),
            expanded: Default::default(),
            _native: cx.observe(&session, |_, _, cx| cx.notify()),
            _subscription: subscription,
        }
    }

    pub fn lines(&self, cx: &gpui::App) -> Vec<ProjectLine> {
        let session = self.session.read(cx);
        session.client().with_state(|s| {
            s.daemon
                .projects()
                .map(|(id, entry)| {
                    let p = s.projects.get(&id);
                    let open = session.open_count(id);
                    ProjectLine {
                        id,
                        name: words::project_name(p),
                        agents: p.map_or(0, |p| p.agent_count()),
                        paused: p.is_some_and(|p| p.is_paused()),
                        archived: entry.archived,
                        open,
                        status: Status::of(
                            open > 0,
                            p.is_some_and(|p| p.agents().any(|a| Status::working(p, a))),
                        ),
                        conversations: p
                            .map(|p| conversations(p, session.conversation(id)))
                            .unwrap_or_default(),
                    }
                })
                .collect()
        })
    }

    pub fn toggle_archive(&mut self, cx: &mut Context<Self>) {
        self.show_archive = !self.show_archive;
        cx.notify();
    }

    pub fn unarchive(&mut self, id: ProjectId, cx: &mut Context<Self>) {
        let client = self.session.read(cx).client().clone();
        cx.spawn(async move |_, _| {
            let _ = client.archive_project(id, false).await;
        })
        .detach();
    }

    pub fn start_new(&mut self, cx: &mut Context<Self>) {
        self.session.update(cx, |s, cx| s.start_new(cx));
        cx.notify();
    }

    fn open_project(&self, project: ProjectId, reveal: bool, cx: &mut Context<Self>) {
        self.session.update(cx, |s, cx| {
            if reveal {
                s.reveal(project, cx);
            } else {
                s.select(project, cx);
            }
        });
        cx.emit(ProjectOpened(project, None));
    }

    fn open_conversation(&self, project: ProjectId, target: ChatTarget, cx: &mut Context<Self>) {
        let opened = self
            .session
            .update(cx, |s, cx| s.select_conversation(project, target, cx));
        if opened {
            cx.emit(ProjectOpened(project, None));
        }
    }
}

fn conversation_rows(
    sidebar: &Sidebar,
    line: &ProjectLine,
    open: bool,
    cx: &Context<Sidebar>,
) -> Vec<AnyElement> {
    let project = line.id;
    let session = sidebar.session.read(cx);
    let list = session
        .project(project, |p, _| {
            let lead = p.project()?.lead;
            let parent = x100_core::thread::ThreadKey::run(lead, p.latest_run(lead)?.run.id);
            let infos = session.native.get(&project).map_or(&[][..], Vec::as_slice);
            Some(crate::agents::subagents::children(p, &parent, true, infos))
        })
        .flatten()
        .unwrap_or_default();
    line.conversations
        .iter()
        .map(|conversation| {
            let on = open && conversation.active;
            let target = conversation.target;
            let key = conversation.key();
            let selector = format!("conversation-{}-{key}", line.name);
            let row = widgets::reachable(widgets::tipped(
                div().id(SharedString::from(format!("conversation-{project}-{key}"))),
                conversation.title.clone().into(),
            ))
            .debug_selector(move || selector.clone())
            .on_mouse_down(
                gpui::MouseButton::Right,
                menu::open(project, Some(target), conversation.title.clone(), cx),
            )
            .aria_selected(on)
            .cursor_pointer()
            .flex_none()
            .flex_1()
            .min_w_0()
            .px(px(8.))
            .py(px(3.))
            .rounded(px(7.))
            .text_size(px(theme::SMALL))
            .whitespace_nowrap()
            .overflow_hidden()
            .text_ellipsis()
            .text_color(if on { theme::text() } else { theme::muted() })
            .when(on, |d| d.bg(theme::selected()))
            .when(!on, |d| d.hover(|s| s.bg(theme::hover())))
            .on_click(
                cx.listener(move |this, _, _, cx| this.open_conversation(project, target, cx)),
            )
            .child(select::label(conversation.title.clone()));
            let active: Vec<_> = list
                .iter()
                .filter(|c| c.active && c.target == target)
                .collect();
            let expanded = sidebar.expanded.contains(&(project, target));
            let control = format!("thread-agents-{project}-{key}");
            let header =
                div()
                    .flex()
                    .items_center()
                    .ml(px(14.))
                    .child(row)
                    .when(!active.is_empty(), |d| {
                        d.child(
                            widgets::reachable(widgets::icon_button(
                                SharedString::from(control.clone()),
                                if expanded {
                                    "Hide active agents"
                                } else {
                                    "Show active agents"
                                },
                                expanded,
                            ))
                            .debug_selector(move || control.clone())
                            .size(px(20.))
                            .child(if expanded { "▾" } else { "▸" })
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if !this.expanded.remove(&(project, target)) {
                                        this.expanded.insert((project, target));
                                    }
                                    cx.notify();
                                },
                            )),
                        )
                    });
            div()
                .flex_none()
                .child(header)
                .when(expanded, |d| {
                    d.children(active.into_iter().map(|c| {
                        let run = c.key.clone();
                        let id = format!("sidebar-agent-{run}");
                        widgets::reachable(widgets::clickable(SharedString::from(id.clone())))
                            .debug_selector(move || id.clone())
                            .ml(px(28.))
                            .px(px(6.))
                            .py(px(4.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .rounded(px(5.))
                            .text_size(px(theme::SMALL))
                            .text_color(theme::muted())
                            .child(widgets::dot(5., theme::live()))
                            .child(
                                div()
                                    .min_w_0()
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(c.name.clone()),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.session
                                    .update(cx, |s, cx| s.select_conversation(project, target, cx));
                                cx.emit(ProjectOpened(project, Some(run.clone())));
                            }))
                    }))
                })
                .into_any_element()
        })
        .collect()
}

fn status_orb(line: &ProjectLine, cx: &Context<Sidebar>) -> gpui::Stateful<gpui::Div> {
    let agents = match line.agents {
        1 => "1 agent".to_owned(),
        n => format!("{n} agents"),
    };
    let pending = line.open > 0;
    let (id, name) = (line.id, line.name.clone());
    line.status
        .orb(
            SharedString::from(format!("status-{id}")),
            &[
                &agents,
                if line.paused { "Paused" } else { "" },
                if pending {
                    "Show what needs your attention"
                } else {
                    ""
                },
            ],
            format!("project-status-{}-{name}", line.status.label()),
            true,
        )
        .debug_selector(move || format!("project-orb-{name}"))
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.open_project(id, pending, cx);
        }))
}

impl Render for Sidebar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let session = self.session.read(cx);
        let selected = session.selected();
        let lines = self.lines(cx);
        let (archived_lines, active_lines): (Vec<_>, Vec<_>) =
            lines.into_iter().partition(|l| l.archived);
        let rows = active_lines.into_iter().flat_map(|line| {
            let on = Some(line.id) == selected;
            let id = line.id;
            let status = (line.status != Status::Inactive).then(|| status_orb(&line, cx));
            let begun = !line.conversations.is_empty();

            let conversations = conversation_rows(self, &line, on, cx);
            let project = div()
                .id(SharedString::from(id.to_string()))
                .cursor_pointer()
                .debug_selector({
                    let name = line.name.clone();
                    move || format!("project-{name}")
                })
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(8.))
                .py(px(4.))
                .min_h(px(32.))
                .rounded(px(8.))
                .when(on && !begun, |d| d.bg(theme::selected()))
                .when(!on || begun, |d| d.hover(|s| s.bg(theme::hover())))
                .on_mouse_down(
                    gpui::MouseButton::Right,
                    menu::open(id, None, line.name.clone(), cx),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.open_project(id, false, cx)))
                .child(
                    div()
                        .debug_selector({
                            let name = line.name.clone();
                            move || format!("project-name-{name}")
                        })
                        .flex_1()
                        .min_w_0()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .text_color(if on { theme::text() } else { theme::muted() })
                        .child(select::label(line.name)),
                )
                .children(status);
            std::iter::once(project.into_any_element()).chain(conversations)
        });
        let archived_count = archived_lines.len();
        let show_archive = self.show_archive;
        let archived_rows: Vec<_> = if show_archive {
            archived_lines
                .into_iter()
                .flat_map(|line| {
                    let on = Some(line.id) == selected;
                    let id = line.id;
                    let unarchive_sel = format!("unarchive-{}", line.name);
                    let row_sel = format!("project-{}", line.name);
                    let begun = !line.conversations.is_empty();
                    let conversations = conversation_rows(self, &line, on, cx);
                    let project = div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            widgets::clickable_active(
                                SharedString::from(format!("archived-{id}")),
                                on,
                            )
                            .debug_selector(move || row_sel.clone())
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .px(px(8.))
                            .py(px(6.))
                            .rounded(px(8.))
                            .when(on && !begun, |d| d.bg(theme::selected()))
                            .on_mouse_down(
                                gpui::MouseButton::Right,
                                menu::open(id, None, line.name.clone(), cx),
                            )
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.open_project(id, false, cx)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_color(theme::muted())
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(select::label(line.name)),
                            ),
                        )
                        .child(
                            widgets::clickable(SharedString::from(format!("unarchive-{id}")))
                                .debug_selector(move || unarchive_sel.clone())
                                .flex_none()
                                .px(px(6.))
                                .py(px(3.))
                                .rounded(px(6.))
                                .text_size(px(theme::TINY))
                                .text_color(theme::muted())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.unarchive(id, cx);
                                }))
                                .child("Restore"),
                        );
                    std::iter::once(project.into_any_element()).chain(conversations)
                })
                .collect()
        } else {
            Vec::new()
        };
        let new_active = selected.is_none();
        let settings_open = session.settings_open();
        let menu = self.menu.as_ref().map(|m| m.draw(cx));
        div()
            .size_full()
            .children(menu)
            .flex()
            .flex_col()
            .gap(px(2.))
            .px(px(10.))
            .py(px(14.))
            .text_size(px(theme::TEXT))
            .child(
                div()
                    .debug_selector(|| "projects-heading".into())
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(8.))
                    .pt(px(4.))
                    .pb(px(8.))
                    .text_size(px(theme::TINY))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::dim())
                    .child("PROJECTS")
                    .child(
                        widgets::icon_button("new-project", "New project", new_active)
                            .debug_selector(|| "new-project".into())
                            .size(px(28.))
                            .on_click(cx.listener(|this, _, _, cx| this.start_new(cx)))
                            .child(icons::plus(20.)),
                    ),
            )
            .child(
                div()
                    .id("project-list")
                    .debug_selector(|| "project-list".into())
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .children(rows)
                    .when(archived_count > 0, |d| {
                        d.child(
                            widgets::clickable("archive-toggle")
                                .debug_selector(|| "archive-toggle".into())
                                .flex_none()
                                .mt(px(10.))
                                .px(px(8.))
                                .py(px(5.))
                                .rounded(px(8.))
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .text_size(px(theme::TINY))
                                .text_color(theme::dim())
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_archive(cx)))
                                .child(if show_archive { "\u{25be}" } else { "\u{25b8}" })
                                .child(format!("Archived ({archived_count})")),
                        )
                        .children(archived_rows)
                    }),
            )
            .child(
                widgets::icon_button(
                    "daemon-settings-open",
                    "Settings for every project",
                    settings_open,
                )
                .debug_selector(|| "daemon-settings-open".into())
                .self_start()
                .size(px(32.))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.session.update(cx, |s, cx| s.open_settings(cx))
                }))
                .child(settings_icon()),
            )
    }
}
