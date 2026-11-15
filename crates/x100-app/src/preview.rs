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
    Window, canvas, div, prelude::*, px,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use x100_client::Change;
use x100_core::fold::ProjectPart;
use x100_core::id::ProjectId;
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
    /// `X100_PREVIEW_HELPER`, or `x100-preview` beside the app's own executable.
    pub fn here() -> Option<Self> {
        let program = match std::env::var_os("X100_PREVIEW_HELPER") {
            Some(path) => PathBuf::from(path),
            None => std::env::current_exe().ok()?.parent()?.join("x100-preview"),
        };
        program.is_file().then_some(Self {
            program,
            window: None,
        })
    }
}

const NOT_X11: &str = "Showing the page in this panel works on Linux under X11 for now.";
const NO_HELPER: &str =
    "To show the page in this panel, install the preview helper, x100-preview, beside the app.";

/// The program to start and the window to put the page in, or why the page cannot show here.
fn embedder(window: &Window, cx: &App) -> Result<(PathBuf, u64), &'static str> {
    let helper = cx.try_global::<PageHelper>();
    let id = helper
        .and_then(|h| h.window)
        .or_else(|| x11_window(window))
        .ok_or(NOT_X11)?;
    let helper = helper.ok_or(NO_HELPER)?;
    Ok((helper.program.clone(), id))
}

fn x11_window(window: &Window) -> Option<u64> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Xcb(h) => Some(h.window.get().into()),
        // Xlib's window id is a C `unsigned long`, which is 32 bits where the target is Windows.
        #[allow(clippy::useless_conversion)]
        RawWindowHandle::Xlib(h) => Some(h.window.into()),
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
    /// A static build in the project's folder, offered when there is no address.
    static_build: Option<PathBuf>,
    /// The builder asked to see the static build here.
    static_opened: bool,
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
            static_build: None,
            static_opened: false,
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
        let (address, code_dir) = self
            .session
            .read(cx)
            .project(self.project, |p, _| {
                let project = p.project();
                (
                    project.and_then(|pr| pr.preview.clone()),
                    project.and_then(|pr| pr.code_dir.clone()),
                )
            })
            .unwrap_or_default();
        let static_build = match (&address, code_dir) {
            (None, Some(dir)) => static_build(&dir),
            _ => None,
        };
        if address == self.address && static_build == self.static_build {
            return;
        }
        self.address = address;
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

    fn toolbar(live: &Live, cx: &mut Context<Self>) -> impl IntoElement {
        let (address, can_go_back, loading) = match &live.page {
            Some(p) => (p.url.clone(), p.can_go_back, p.loading),
            None => (live.url.clone(), false, true),
        };
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(8.))
            .border_b_1()
            .border_color(theme::line())
            .child(
                widgets::button("preview-back", "Back")
                    .debug_selector(|| "preview-back".into())
                    .when(!can_go_back, |b| b.opacity(0.4).cursor_default())
                    .when(can_go_back, |b| {
                        b.on_click(cx.listener(|this, _, _, _| this.send(Command::Back)))
                    }),
            )
            .child(
                widgets::button("preview-reload", "Reload")
                    .debug_selector(|| "preview-reload".into())
                    .on_click(cx.listener(|this, _, _, _| this.send(Command::Reload))),
            )
            .child(
                div()
                    .id("preview-address")
                    .debug_selector(|| "preview-address".into())
                    .flex_1()
                    .min_w_0()
                    .px(px(10.))
                    .py(px(5.))
                    .rounded(px(7.))
                    .bg(theme::raised())
                    .text_size(px(theme::SMALL))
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
                    .p(px(24.))
                    .text_size(px(theme::TEXT))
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
                    .text_size(px(theme::TEXT))
                    .text_color(theme::muted())
                    .child("The current development build is at"),
            )
            .child(
                div()
                    .id("preview-link")
                    .debug_selector(|| "preview-link".into())
                    .text_size(px(15.))
                    .text_color(theme::link())
                    .cursor_pointer()
                    .hover(|s| s.underline())
                    .on_click(cx.listener(|this, _, _, cx| this.open_in_browser(cx)))
                    .child(address),
            )
            .child(
                div().mt(px(6.)).child(
                    widgets::button("preview-open", "Open in your browser")
                        .debug_selector(|| "preview-open".into())
                        .on_click(cx.listener(|this, _, _, cx| this.open_in_browser(cx))),
                ),
            )
            .when_some(why, |d, why| {
                d.child(
                    div()
                        .mt(px(10.))
                        .text_size(px(theme::SMALL))
                        .text_color(theme::dim())
                        .child(why),
                )
            })
    }
}

fn page() -> gpui::Div {
    div().size_full().flex().flex_col().gap(px(10.)).p(px(24.))
}

impl Render for PreviewView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wanted = self.wanted();
        if let (Some(url), Shown::Off) = (&wanted, &self.shown) {
            self.start(url.clone(), window, cx);
        }
        match (&self.shown, wanted) {
            (Shown::On(live), _) => div()
                .size_full()
                .flex()
                .flex_col()
                .child(Self::toolbar(live, cx))
                .child(Self::page_area(cx))
                .into_any_element(),
            (Shown::Ended, Some(url)) => self
                .link(url, None, cx)
                .child(
                    div()
                        .text_size(px(theme::SMALL))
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
            (_, None) => match self.static_build.clone() {
                Some(path) => page()
                    .child(
                        div()
                            .text_size(px(theme::TEXT))
                            .text_color(theme::muted())
                            .child("No server is running for this project. It has a static build at"),
                    )
                    .child(
                        div()
                            .text_size(px(15.))
                            .text_color(theme::text())
                            .child(path.display().to_string()),
                    )
                    .child(
                        div().mt(px(6.)).child(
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
                            .text_size(px(theme::TEXT))
                            .text_color(theme::dim())
                            .child("There is no preview yet. The page shows here once the team has a development build running."),
                    )
                    .into_any_element(),
            },
        }
    }
}
