//! The projects sidebar: every project with its live indicator, its agent count and, when
//! something in it waits for the builder, how many; a project not set up yet as "Untitled"; and
//! "+" in the PROJECTS heading, which opens the start of another one. That project is created
//! only when its first message is sent. At its foot, the daemon's own settings, those for every
//! project, marked with how many of the daemon's own items wait, such as a harness that cannot
//! be used.

use std::time::Duration;

use gpui::{
    Bounds, BoxShadow, Context, Entity, FocusHandle, FontWeight, KeyDownEvent, PathBuilder, Pixels,
    SharedString, Subscription, WeakEntity, Window, canvas, div, point, prelude::*, px,
};
use x100_client::Change;
use x100_core::fold::ProjectPart;
use x100_core::id::ProjectId;

use crate::select;
use crate::session::{Session, SessionEvent};
use crate::shell::Shell;
use crate::{theme, widgets, words};

/// Floating tooltip shown when hovering the sidebar's settings icon.
struct IconTooltip(SharedString);

impl Render for IconTooltip {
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

/// A crisp 12px agent face icon beside the agent count in the sidebar. Drawn without the `face`
/// debug selector so agent-appearance tests only match actual agent faces.
fn agent_icon() -> impl IntoElement {
    div().flex_none().size(px(12.)).child(
        canvas(
            |_, _, _| (),
            |bounds: Bounds<Pixels>, (), window, _| {
                let s = f32::from(bounds.size.width.min(bounds.size.height));
                let o = bounds.origin;
                let at = |x: f32, y: f32| point(o.x + px(x * s), o.y + px(y * s));
                let colour = theme::body();

                // Soft rounded square head outline matching x100's agent face style.
                let corners = [
                    (0.12, 0.24),
                    (0.24, 0.12),
                    (0.76, 0.12),
                    (0.88, 0.24),
                    (0.88, 0.76),
                    (0.76, 0.88),
                    (0.24, 0.88),
                    (0.12, 0.76),
                ];
                let pts: Vec<_> = corners.iter().map(|(x, y)| at(*x, *y)).collect();
                let mut outline = PathBuilder::stroke(px(1.2));
                outline.add_polygon(&pts, true);
                if let Ok(path) = outline.build() {
                    window.paint_path(path, colour);
                }

                // Two small eyes inside the head.
                let (ew, eh) = (s * 0.15, s * 0.21);
                for cx in [0.36, 0.64] {
                    let b = Bounds::new(
                        point(o.x + px(cx * s - ew / 2.), o.y + px(0.48 * s - eh / 2.)),
                        gpui::size(px(ew), px(eh)),
                    );
                    window.paint_quad(gpui::fill(b, colour).corner_radii(px(ew / 2.)));
                }
            },
        )
        .size_full(),
    )
}

/// A crisp 16px gear icon for Settings for every project at the foot of the sidebar.
fn settings_icon() -> impl IntoElement {
    div().flex_none().size(px(16.)).child(
        canvas(
            |_, _, _| (),
            |bounds: Bounds<Pixels>, (), window, _| {
                let s = f32::from(bounds.size.width.min(bounds.size.height));
                let cx = f32::from(bounds.origin.x) + s * 0.5;
                let cy = f32::from(bounds.origin.y) + s * 0.5;
                let colour = theme::text();
                let stroke = px(1.35);

                // Inner axle ring.
                let r_inner = s * 0.15;
                let inner_pts: Vec<_> = (0..16)
                    .map(|i| {
                        let a = i as f32 * std::f32::consts::TAU / 16.;
                        point(px(cx + r_inner * a.cos()), px(cy + r_inner * a.sin()))
                    })
                    .collect();
                let mut inner = PathBuilder::stroke(stroke);
                inner.add_polygon(&inner_pts, true);
                if let Ok(path) = inner.build() {
                    window.paint_path(path, colour);
                }

                // Outer body ring.
                let r_body = s * 0.31;
                let body_pts: Vec<_> = (0..24)
                    .map(|i| {
                        let a = i as f32 * std::f32::consts::TAU / 24.;
                        point(px(cx + r_body * a.cos()), px(cy + r_body * a.sin()))
                    })
                    .collect();
                let mut body = PathBuilder::stroke(stroke);
                body.add_polygon(&body_pts, true);
                if let Ok(path) = body.build() {
                    window.paint_path(path, colour);
                }

                // Eight evenly spaced gear teeth.
                let r_tip = s * 0.44;
                for i in 0..8 {
                    let a = i as f32 * std::f32::consts::FRAC_PI_4;
                    let mut tooth = PathBuilder::stroke(px(1.6));
                    tooth.move_to(point(px(cx + r_body * a.cos()), px(cy + r_body * a.sin())));
                    tooth.line_to(point(px(cx + r_tip * a.cos()), px(cy + r_tip * a.sin())));
                    if let Ok(path) = tooth.build() {
                        window.paint_path(path, colour);
                    }
                }
            },
        )
        .size_full(),
    )
}

/// The sidebar's line for one project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectLine {
    pub id: ProjectId,
    pub name: String,
    pub live: bool,
    pub agents: usize,
    pub paused: bool,
    pub archived: bool,
    /// How many items in it wait for the builder.
    pub waiting: usize,
}

pub struct Sidebar {
    session: Entity<Session>,
    shell: WeakEntity<Shell>,
    show_archive: bool,
    /// The "+" that starts a new project takes the keyboard's focus too.
    new_focus: FocusHandle,
    _subscription: Subscription,
}

impl Sidebar {
    pub fn new(session: Entity<Session>, shell: WeakEntity<Shell>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |_, _, event, cx| {
            let ours = match event {
                SessionEvent::Changed(Change::Project { changes, .. }) => {
                    changes.parts.contains(&ProjectPart::Sidebar)
                        || changes.parts.contains(&ProjectPart::Team)
                }
                SessionEvent::Changed(_) | SessionEvent::Selected | SessionEvent::Needs => true,
                SessionEvent::Preview | SessionEvent::Waiting => false,
            };
            if ours {
                cx.notify();
            }
        });
        Self {
            session,
            shell,
            show_archive: false,
            new_focus: cx.focus_handle(),
            _subscription: subscription,
        }
    }

    /// What the sidebar lists, in the daemon's order (active and archived).
    pub fn lines(&self, cx: &gpui::App) -> Vec<ProjectLine> {
        let session = self.session.read(cx);
        session.client().with_state(|s| {
            s.daemon
                .projects()
                .map(|(id, entry)| {
                    let p = s.projects.get(&id);
                    ProjectLine {
                        id,
                        name: words::project_name(p),
                        live: p.is_some_and(|p| p.is_live()),
                        agents: p.map_or(0, |p| p.agent_count()),
                        paused: p.is_some_and(|p| p.is_paused()),
                        archived: entry.archived,
                        waiting: session.waiting_in(Some(id)).count(),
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

    /// Opens `project`, on the oldest thing in it that waits for the builder if one does.
    pub fn open(&mut self, project: ProjectId, cx: &mut Context<Self>) {
        let first = self
            .session
            .read(cx)
            .waiting_in(Some(project))
            .next()
            .cloned();
        self.session.update(cx, |s, cx| s.select(project, cx));
        if let (Some(item), Some(shell)) = (first, self.shell.upgrade()) {
            shell.update(cx, |shell, cx| shell.show_waiting(project, &item, cx));
        }
    }

    /// Opens the start of a new project.
    pub fn start_new(&mut self, cx: &mut Context<Self>) {
        self.session.update(cx, |s, cx| s.start_new(cx));
        cx.notify();
    }
}

impl Render for Sidebar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let session = self.session.read(cx);
        let daemon_waiting = session.waiting_in(None).count();
        let selected = session.selected();
        let lines = self.lines(cx);
        let (archived_lines, active_lines): (Vec<_>, Vec<_>) =
            lines.into_iter().partition(|l| l.archived);
        let rows = active_lines.into_iter().map(|line| {
            let on = Some(line.id) == selected;
            let id = line.id;
            widgets::clickable_active(SharedString::from(id.to_string()), on)
                .debug_selector({
                    let name = line.name.clone();
                    move || format!("project-{name}")
                })
                .flex()
                .items_center()
                .gap(px(8.))
                .p(px(8.))
                .rounded(px(8.))
                .when(on, |d| d.bg(theme::selected()))
                .on_click(cx.listener(move |this, _, _, cx| this.open(id, cx)))
                .child(widgets::dot(
                    7.,
                    if line.live {
                        theme::live()
                    } else {
                        gpui::rgb(0x3a3a3d)
                    },
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(select::label(line.name.clone())),
                )
                .when(line.waiting > 0, |d| {
                    d.child(waiting_mark(&line.name, line.waiting))
                })
                .child(if line.paused {
                    div()
                        .flex_none()
                        .text_size(px(theme::TINY))
                        .text_color(theme::ask())
                        .child(select::label("Paused".to_owned()))
                } else {
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .text_size(px(theme::TINY))
                        .text_color(theme::body())
                        .child(select::label(line.agents.to_string()))
                        .child(agent_icon())
                })
        });
        let archived_count = archived_lines.len();
        let show_archive = self.show_archive;
        let archived_rows: Vec<_> = if show_archive {
            archived_lines
                .into_iter()
                .map(|line| {
                    let on = Some(line.id) == selected;
                    let id = line.id;
                    let unarchive_sel = format!("unarchive-{}", line.name);
                    let row_sel = format!("project-{}", line.name);
                    div()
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
                            .when(on, |d| d.bg(theme::selected()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.session.update(cx, |s, cx| s.select(id, cx))
                            }))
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
                        )
                })
                .collect()
        } else {
            Vec::new()
        };
        let new_active = selected.is_none() && !session.settings_open();
        let settings_open = session.settings_open();
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(2.))
            .px(px(10.))
            .py(px(14.))
            .text_size(px(theme::TEXT))
            .child(
                div()
                    .flex()
                    .items_center()
                    .pl(px(8.))
                    .pr(px(2.))
                    .pb(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(theme::TINY))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::dim())
                            .child("PROJECTS"),
                    )
                    .child(
                        // Starting a new project is a place of its own, shown as selected.
                        widgets::clickable_active("new-project", new_active)
                            .debug_selector(|| "new-project".into())
                            .track_focus(&self.new_focus)
                            .size(px(24.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(theme::ROW_TEXT))
                            .text_color(theme::body())
                            .when(new_active, |d| d.bg(theme::selected()))
                            .tooltip_show_delay(Duration::from_millis(180))
                            .tooltip(|_, cx| cx.new(|_| IconTooltip("New project".into())).into())
                            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                                if matches!(e.keystroke.key.as_str(), "enter" | "space") {
                                    this.start_new(cx);
                                }
                            }))
                            .on_click(cx.listener(|this, _, _, cx| this.start_new(cx)))
                            .child("+"),
                    ),
            )
            .children(rows)
            .when(archived_count > 0, |d| {
                d.child(
                    widgets::clickable("archive-toggle")
                        .debug_selector(|| "archive-toggle".into())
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
            })
            .child(div().flex_1())
            .child(
                widgets::clickable_active("daemon-settings-open", settings_open)
                    .debug_selector(|| "daemon-settings-open".into())
                    .self_start()
                    .size(px(28.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(settings_open, |d| d.bg(theme::selected()))
                    .tooltip_show_delay(Duration::from_millis(180))
                    .tooltip(|_, cx| {
                        cx.new(|_| IconTooltip("Settings for every project".into()))
                            .into()
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.session.update(cx, |s, cx| s.open_settings(cx))
                    }))
                    .relative()
                    .child(settings_icon())
                    .when(daemon_waiting > 0, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(-4.))
                                .right(px(-8.))
                                .child(waiting_mark("daemon", daemon_waiting)),
                        )
                    }),
            )
    }
}

/// The small mark on a row whose project has something waiting for the builder, with how many.
fn waiting_mark(of: &str, count: usize) -> impl IntoElement {
    let selector = format!("waiting-{of}");
    div()
        .debug_selector(move || selector.clone())
        .flex_none()
        .min_w(px(16.))
        .h(px(16.))
        .px(px(4.))
        .rounded(px(8.))
        .bg(theme::ask())
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(theme::TINY))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::bg())
        .child(count.to_string())
}
