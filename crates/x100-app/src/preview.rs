//! The Preview tab: the project's development build, shown in the panel by the preview helper
//! (`x100-preview`), with Back, Reload and its address. Where the helper cannot run, the tab is a
//! link that opens the build in the builder's own browser, and says why.
//!
//! The helper is started the first time the tab shows a page, hidden whenever the panel is not
//! drawn (another tab or another project), and stopped when the address goes or the view does.
//! With no address, a static build in the project's folder is offered instead.

use std::path::{Path, PathBuf};

use gpui::{
    App, Context, DispatchPhase, Entity, Global, MouseDownEvent, SharedString, Subscription, Task,
    Window, canvas, div, prelude::*,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use x100_client::Change;
use x100_core::environment::{Environment, EnvironmentKind};
use x100_core::fold::ProjectPart;
use x100_core::id::ProjectId;
use x100_core::process::PreviewCommand;
use x100_preview::{Command, Event, Helper, Page, Rect};

use crate::session::{Session, SessionEvent};
use crate::{theme, widgets};

/// The preview helper this app starts. Set by [`crate::init`] when one is installed.
pub struct PageHelper {
    pub program: PathBuf,
    /// The window id to give the helper instead of the window's own: GPUI's test window has
    /// none. `None` everywhere else.
    pub window: Option<u64>,
}

impl Global for PageHelper {}

impl PageHelper {
    /// `X100_PREVIEW_HELPER`, or `x100-preview` (`.exe` on Windows) beside the app's executable.
    pub fn here() -> Option<Self> {
        let program = match std::env::var_os("X100_PREVIEW_HELPER") {
            Some(path) => PathBuf::from(path),
            None => {
                let name = format!("x100-preview{}", std::env::consts::EXE_SUFFIX);
                std::env::current_exe().ok()?.parent()?.join(name)
            }
        };
        program.is_file().then_some(Self {
            program,
            window: None,
        })
    }
}

const NOT_EMBEDDABLE: &str =
    "Showing the page in this panel works on Windows and on Linux under X11.";
const NO_HELPER: &str =
    "To show the page in this panel, install the preview helper, x100-preview, beside the app.";

/// The program to start and the window to put the page in, or why the page cannot show here.
fn embedder(window: &Window, cx: &App) -> Result<(PathBuf, u64), &'static str> {
    let helper = cx.try_global::<PageHelper>();
    let id = helper
        .and_then(|h| h.window)
        .or_else(|| native_window(window))
        .ok_or(NOT_EMBEDDABLE)?;
    let helper = helper.ok_or(NO_HELPER)?;
    Ok((helper.program.clone(), id))
}

fn native_window(window: &Window) -> Option<u64> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Xcb(h) => Some(h.window.get().into()),
        // Xlib's window id is a C `unsigned long`, which is 32 bits where the target is Windows.
        #[allow(clippy::useless_conversion)]
        RawWindowHandle::Xlib(h) => Some(h.window.into()),
        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as usize as u64),
        _ => None,
    }
}

/// Where a project built as static files keeps its page, in the order looked for.
const STATIC_PAGES: [&str; 4] = [
    "index.html",
    "dist/index.html",
    "build/index.html",
    "out/index.html",
];

fn static_build(code_dir: &Path) -> Option<PathBuf> {
    STATIC_PAGES
        .iter()
        .map(|p| code_dir.join(p))
        .find(|p| p.is_file())
}

fn file_url(path: &Path) -> Option<String> {
    url::Url::from_file_path(path).ok().map(String::from)
}

/// The page in the panel.
enum Shown {
    /// Nothing is showing in the panel.
    Off,
    On(Live),
    /// The helper ended without being asked to.
    Ended,
}

struct Live {
    helper: Helper,
    /// The address the helper was last told to open.
    url: String,
    /// What the helper last said about the page.
    page: Option<Page>,
    /// Whether the page has keyboard focus, so a click elsewhere must hand it back.
    focused: bool,
    /// Where the page was last placed, or `None` while it is hidden.
    placed: Option<Rect>,
    _events: Task<()>,
}

impl Live {
    fn send(&mut self, command: Command) {
        if let Err(e) = self.helper.send(&command) {
            log::warn!("the preview helper did not take {command:?}: {e}");
        }
    }
}

pub struct PreviewView {
    session: Entity<Session>,
    project: ProjectId,
    /// The project's preview address.
    address: Option<String>,
    /// Recorded command and port to start the project's preview on `main` when none is running.
    preview_command: Option<PreviewCommand>,
    /// Whether `projects.start_preview` is currently in flight.
    starting: bool,
    /// Avoid looping auto-start retries if the preview command fails on open.
    auto_tried: bool,
    /// Error from the last `projects.start_preview` attempt, if it failed.
    start_error: Option<String>,
    _start: Option<Task<()>>,
    /// A static build in the project's folder, offered when there is no address.
    static_build: Option<PathBuf>,
    /// The builder asked to see the static build here.
    static_opened: bool,
    /// Registered local and Homebox remote environments for this project.
    environments: Vec<Environment>,
    shown: Shown,
    _subscription: Subscription,
}

impl PreviewView {
    pub fn new(session: Entity<Session>, project: ProjectId, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| {
            let ours = match event {
                SessionEvent::Changed(Change::Project { project, changes }) => {
                    *project == this.project && changes.parts.contains(&ProjectPart::Preview)
                }
                SessionEvent::Changed(Change::Reset) => true,
                _ => false,
            };
            if ours {
                this.refresh(cx);
            }
        });
        let mut view = Self {
            session,
            project,
            address: None,
            preview_command: None,
            starting: false,
            auto_tried: false,
            start_error: None,
            _start: None,
            static_build: None,
            static_opened: false,
            environments: Vec::new(),
            shown: Shown::Off,
            _subscription: subscription,
        };
        view.refresh(cx);
        view
    }

    /// The address of the development build, when the project has one.
    pub fn address(&self) -> Option<&str> {
        self.address.as_deref()
    }

    /// The static build offered when there is no address.
    pub fn static_build(&self) -> Option<&Path> {
        self.static_build.as_deref()
    }

    /// What the helper last said about the page in the panel.
    pub fn page(&self) -> Option<&Page> {
        match &self.shown {
            Shown::On(live) => live.page.as_ref(),
            _ => None,
        }
    }

    /// Whether the page holds keyboard focus.
    pub fn has_focus(&self) -> bool {
        matches!(&self.shown, Shown::On(live) if live.focused)
    }

    /// Whether the helper is running.
    pub fn showing(&self) -> bool {
        matches!(self.shown, Shown::On(_))
    }

    /// The page the panel should show: the server's, or the static build once asked for.
    fn wanted(&self) -> Option<String> {
        self.address.clone().or_else(|| {
            self.static_opened
                .then(|| self.static_build.as_deref().and_then(file_url))
                .flatten()
        })
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let (address, preview_command, code_dir, environments) = self
            .session
            .read(cx)
            .project(self.project, |p, _| {
                let project = p.project();
                (
                    project.and_then(|pr| pr.preview.clone()),
                    project.and_then(|pr| pr.preview_command.clone()),
                    project.and_then(|pr| pr.code_dir.clone()),
                    p.environments().cloned().collect::<Vec<_>>(),
                )
            })
            .unwrap_or_default();
        let static_build = match (&address, code_dir) {
            (None, Some(dir)) => static_build(&dir),
            _ => None,
        };
        if address == self.address
            && preview_command == self.preview_command
            && static_build == self.static_build
            && environments == self.environments
        {
            return;
        }
        self.environments = environments;
        if preview_command != self.preview_command {
            self.auto_tried = false;
            self.start_error = None;
        }
        if address.is_some() {
            self.starting = false;
            self.start_error = None;
            self.auto_tried = false;
        }
        self.address = address;
        self.preview_command = preview_command;
        self.static_build = static_build;
        match (self.wanted(), &mut self.shown) {
            (None, _) | (Some(_), Shown::Ended) => self.shown = Shown::Off,
            (Some(url), Shown::On(live)) if live.url != url => {
                live.send(Command::Load { url: url.clone() });
                live.url = url;
            }
            _ => {}
        }
        cx.notify();
    }

    /// Asks the daemon to start or restart the project's preview server on `main`.
    fn start_preview(&mut self, cx: &mut Context<Self>) {
        if self.starting {
            return;
        }
        self.starting = true;
        self.auto_tried = true;
        self.start_error = None;
        let client = self.session.read(cx).client().clone();
        let project = self.project;
        self._start = Some(cx.spawn(async move |this, cx| {
            let result = client.request(x100_proto::StartPreview { project }).await;
            let _ = this.update(cx, |v, cx| {
                v.starting = false;
                match result {
                    Ok(_) => v.start_error = None,
                    Err(e) => v.start_error = Some(e.to_string()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Starts the helper on `url` when the page can show here and is not showing yet.
    fn start(&mut self, url: String, window: &Window, cx: &mut Context<Self>) {
        let Ok((program, parent)) = embedder(window, cx) else {
            return;
        };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let helper = match Helper::start(&program, parent, move |e| {
            let _ = tx.send(e);
        }) {
            Ok(helper) => helper,
            Err(e) => {
                log::warn!(
                    "the preview helper {} did not start: {e}",
                    program.display()
                );
                self.shown = Shown::Ended;
                return;
            }
        };
        let events = cx.spawn(async move |this, cx| {
            while let Some(event) = rx.recv().await {
                let ended = event.is_none();
                if this.update(cx, |v, cx| v.heard(event, cx)).is_err() || ended {
                    return;
                }
            }
        });
        let mut live = Live {
            helper,
            url: url.clone(),
            page: None,
            focused: false,
            placed: None,
            _events: events,
        };
        live.send(Command::Load { url });
        self.shown = Shown::On(live);
    }

    fn heard(&mut self, event: Option<Event>, cx: &mut Context<Self>) {
        let Shown::On(live) = &mut self.shown else {
            return;
        };
        match event {
            Some(Event::Page(page)) => live.page = Some(page),
            Some(Event::Focused) => live.focused = true,
            None => self.shown = Shown::Ended,
        }
        cx.notify();
    }

    /// Puts the page over the panel's page area, in the window's device pixels.
    fn place(&mut self, rect: Rect) {
        if let Shown::On(live) = &mut self.shown
            && live.placed != Some(rect)
        {
            live.send(Command::Place(rect));
            live.placed = Some(rect);
        }
    }

    /// Hides the page: the panel is no longer drawn. It is placed again when it is.
    pub fn hide(&mut self) {
        if let Shown::On(live) = &mut self.shown
            && live.placed.take().is_some()
        {
            live.send(Command::Hide);
        }
    }

    /// Hands keyboard focus back to the app after a click outside the page.
    fn blur(&mut self) {
        if let Shown::On(live) = &mut self.shown
            && live.focused
        {
            live.send(Command::Blur);
            live.focused = false;
        }
    }

    fn send(&mut self, command: Command) {
        if let Shown::On(live) = &mut self.shown {
            live.send(command);
        }
    }

    /// Opens the page the panel shows, or the address, in the builder's browser.
    pub fn open_in_browser(&self, cx: &mut Context<Self>) {
        let url = match &self.shown {
            Shown::On(live) => live.page.as_ref().map_or(&live.url, |p| &p.url).clone(),
            _ => match self.wanted() {
                Some(url) => url,
                None => return,
            },
        };
        cx.open_url(&url);
    }

    /// Opens the static build: here when the page can show here, else in the browser.
    fn open_static(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(url) = self.static_build.as_deref().and_then(file_url) else {
            return;
        };
        if embedder(window, cx).is_ok() {
            self.static_opened = true;
            cx.notify();
        } else {
            cx.open_url(&url);
        }
    }

    fn toolbar(
        live: &Live,
        can_restart: bool,
        starting: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (address, can_go_back, loading) = match &live.page {
            Some(p) => (p.url.clone(), p.can_go_back, p.loading),
            None => (live.url.clone(), false, true),
        };
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(crate::theme::px(8.))
            .px(crate::theme::px(12.))
            .py(crate::theme::px(8.))
            .child(
                widgets::button("preview-back", "Back")
                    .debug_selector(|| "preview-back".into())
                    .when(!can_go_back, |b| b.opacity(0.35).cursor_default())
                    .when(can_go_back, |b| {
                        b.on_click(cx.listener(|this, _, _, _| this.send(Command::Back)))
                    }),
            )
            .child(
                widgets::button("preview-reload", "Reload")
                    .debug_selector(|| "preview-reload".into())
                    .on_click(cx.listener(|this, _, _, _| this.send(Command::Reload))),
            )
            .when(can_restart, |d| {
                d.child(
                    widgets::button(
                        "preview-restart",
                        if starting { "Restarting…" } else { "Restart" },
                    )
                    .debug_selector(|| "preview-restart".into())
                    .when(starting, |b| b.opacity(0.35).cursor_default())
                    .when(!starting, |b| {
                        b.on_click(cx.listener(|this, _, _, cx| this.start_preview(cx)))
                    }),
                )
            })
            .child(
                div()
                    .id("preview-address")
                    .debug_selector(|| "preview-address".into())
                    .flex_1()
                    .min_w_0()
                    .px(crate::theme::px(10.))
                    .py(crate::theme::px(5.))
                    .rounded(crate::theme::px(7.))
                    .bg(theme::raised())
                    .text_size(crate::theme::px(theme::SMALL))
                    .text_color(if loading {
                        theme::muted()
                    } else {
                        theme::text()
                    })
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(address),
            )
            .child(
                widgets::button("preview-open", "Open in your browser")
                    .debug_selector(|| "preview-open".into())
                    .on_click(cx.listener(|this, _, _, cx| this.open_in_browser(cx))),
            )
    }

    /// The area the page is placed over. It is placed and given back focus from here, so it
    /// shows only while this is drawn.
    fn page_area(cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        let blur = this.clone();
        div()
            .id("preview-page")
            .debug_selector(|| "preview-page".into())
            .flex_1()
            .min_h_0()
            .relative()
            .bg(theme::raised())
            .child(
                div()
                    .p(crate::theme::px(24.))
                    .text_size(crate::theme::px(theme::TEXT))
                    .text_color(theme::dim())
                    .child("Loading the page…"),
            )
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let scale = window.scale_factor();
                        let device = |p: gpui::Pixels| (f32::from(p) * scale).round();
                        let rect = Rect {
                            x: device(bounds.origin.x) as i32,
                            y: device(bounds.origin.y) as i32,
                            width: device(bounds.size.width) as u32,
                            height: device(bounds.size.height) as u32,
                        };
                        let _ = this.update(cx, |v, _| v.place(rect));
                    },
                    move |_, _, window, _| {
                        let blur = blur.clone();
                        window.on_mouse_event(move |_: &MouseDownEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture {
                                let _ = blur.update(cx, |v, _| v.blur());
                            }
                        });
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
    }

    /// The link to the build, with why it is not shown here.
    fn link(
        &self,
        address: String,
        why: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        page()
            .child(
                div()
                    .text_size(crate::theme::px(theme::TEXT))
                    .text_color(theme::muted())
                    .child("The current development build is at"),
            )
            .child(
                widgets::clickable("preview-link")
                    .debug_selector(|| "preview-link".into())
                    .text_size(crate::theme::px(15.))
                    .on_click(cx.listener(|this, _, _, cx| this.open_in_browser(cx)))
                    .child(address),
            )
            .child(
                div().mt(crate::theme::px(6.)).child(
                    widgets::button("preview-open", "Open in your browser")
                        .debug_selector(|| "preview-open".into())
                        .on_click(cx.listener(|this, _, _, cx| this.open_in_browser(cx))),
                ),
            )
            .when_some(why, |d, why| {
                d.child(
                    div()
                        .mt(crate::theme::px(10.))
                        .text_size(crate::theme::px(theme::SMALL))
                        .text_color(theme::dim())
                        .child(why),
                )
            })
    }
}

fn page() -> gpui::Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .gap(crate::theme::px(10.))
        .p(crate::theme::px(24.))
}

impl Render for PreviewView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.address.is_none()
            && self.preview_command.is_some()
            && !self.starting
            && !self.auto_tried
        {
            self.start_preview(cx);
        }
        let wanted = self.wanted();
        if let (Some(url), Shown::Off) = (&wanted, &self.shown) {
            self.start(url.clone(), window, cx);
        }
        let can_restart = self.preview_command.is_some();
        match (&self.shown, wanted) {
            (Shown::On(live), _) => div()
                .size_full()
                .flex()
                .flex_col()
                .child(Self::toolbar(live, can_restart, self.starting, cx))
                .child(Self::page_area(cx))
                .into_any_element(),
            (Shown::Ended, Some(url)) => self
                .link(url, None, cx)
                .child(
                    div()
                        .text_size(crate::theme::px(theme::SMALL))
                        .text_color(theme::error())
                        .child("The page view stopped."),
                )
                .child(
                    div().child(
                        widgets::button("preview-again", "Show it here again")
                            .debug_selector(|| "preview-again".into())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.shown = Shown::Off;
                                cx.notify();
                            })),
                    ),
                )
                .into_any_element(),
            (Shown::Off, Some(url)) => {
                let why = embedder(window, cx).err().map(SharedString::from);
                self.link(url, why, cx).into_any_element()
            }
            (_, None) if self.starting => {
                let label = self
                    .preview_command
                    .as_ref()
                    .map(|c| format!("Starting preview ({})…", c.command))
                    .unwrap_or_else(|| "Starting preview…".into());
                page()
                    .child(
                        div()
                            .text_size(crate::theme::px(theme::TEXT))
                            .text_color(theme::muted())
                            .child(label),
                    )
                    .into_any_element()
            }
            (_, None) if self.preview_command.is_some() => {
                let cmd = self
                    .preview_command
                    .as_ref()
                    .map(|c| c.command.clone())
                    .unwrap_or_default();
                let err = self.start_error.clone();
                page()
                    .child(
                        div()
                            .text_size(crate::theme::px(theme::TEXT))
                            .text_color(theme::muted())
                            .child(format!("Preview server is stopped ({cmd}).")),
                    )
                    .when_some(err, |d, err| {
                        d.child(
                            div()
                                .text_size(crate::theme::px(theme::SMALL))
                                .text_color(theme::error())
                                .child(err),
                        )
                    })
                    .child(
                        div().mt(crate::theme::px(6.)).child(
                            widgets::button("preview-start", "Start preview")
                                .debug_selector(|| "preview-start".into())
                                .on_click(cx.listener(|this, _, _, cx| this.start_preview(cx))),
                        ),
                    )
                    .into_any_element()
            }
            (_, None) => match self.static_build.clone() {
                Some(path) => page()
                    .child(
                        div()
                            .text_size(crate::theme::px(theme::TEXT))
                            .text_color(theme::muted())
                            .child("No server is running for this project. It has a static build at"),
                    )
                    .child(
                        div()
                            .text_size(crate::theme::px(15.))
                            .text_color(theme::text())
                            .child(path.display().to_string()),
                    )
                    .child(
                        div().mt(crate::theme::px(6.)).child(
                            widgets::button("preview-open-static", "Open it")
                                .debug_selector(|| "preview-open-static".into())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_static(window, cx)
                                })),
                        ),
                    )
                    .into_any_element(),
                None => page()
                    .child(
                        div()
                            .text_size(crate::theme::px(theme::TEXT))
                            .text_color(theme::dim())
                            .child("There is no preview yet. The page shows here once the team has a development build running."),
                    )
                    .when(!self.environments.is_empty(), |d| {
                        d.child(
                            div()
                                .mt(crate::theme::px(12.))
                                .flex()
                                .flex_col()
                                .gap(crate::theme::px(6.))
                                .child(
                                    div()
                                        .text_size(crate::theme::px(theme::TINY))
                                        .text_color(theme::dim())
                                        .child("ENVIRONMENTS"),
                                )
                                .children(self.environments.iter().map(|env| {
                                    let kind = match &env.kind {
                                        EnvironmentKind::Local { .. } => "Local",
                                        EnvironmentKind::Homebox { .. } => "Homebox",
                                    };
                                    let url = env
                                        .url
                                        .as_deref()
                                        .map(|u| format!(" \u{b7} {u}"))
                                        .unwrap_or_default();
                                    div()
                                        .text_size(crate::theme::px(theme::SMALL))
                                        .text_color(theme::muted())
                                        .child(format!(
                                            "{} ({kind}, {:?}, {:?}){url}",
                                            env.name, env.purpose, env.status
                                        ))
                                })),
                        )
                    })
                    .into_any_element(),
            },
        }
    }
}
