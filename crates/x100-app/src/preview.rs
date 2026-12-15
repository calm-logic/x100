use std::path::{Path, PathBuf};

use crate::zoom::px;
use gpui::{Context, Entity, EventEmitter, Subscription, Task, Window, div, prelude::*};
use x100_client::Change;
use x100_core::environment::{Environment, EnvironmentKind};
use x100_core::fold::ProjectPart;
use x100_core::id::ProjectId;
use x100_core::process::PreviewCommand;
use x100_preview::Pages;

use crate::session::{Session, SessionEvent};
use crate::tabs::Open;
use crate::web::{self, PageView};
use crate::{theme, widgets};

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

struct Page {
    wanted: String,
    view: Entity<PageView>,
    _opens: Subscription,
}

impl EventEmitter<Open> for PreviewView {}

pub struct PreviewView {
    session: Entity<Session>,
    project: ProjectId,
    address: Option<String>,
    preview_command: Option<PreviewCommand>,
    starting: bool,
    auto_tried: bool,
    start_error: Option<String>,
    _start: Option<Task<()>>,
    static_build: Option<PathBuf>,
    static_opened: bool,
    environments: Vec<Environment>,
    page: Option<Page>,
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
            page: None,
            _subscription: subscription,
        };
        view.refresh(cx);
        view
    }

    pub fn address(&self) -> Option<&str> {
        self.address.as_deref()
    }

    pub fn static_build(&self) -> Option<&Path> {
        self.static_build.as_deref()
    }

    pub fn page(&self) -> Option<&Entity<PageView>> {
        self.page.as_ref().map(|page| &page.view)
    }

    pub fn go(&mut self, address: String, cx: &mut Context<Self>) {
        self.follow_wanted(cx);
        let Some(page) = &self.page else { return };
        page.view.update(cx, |page, cx| {
            if !web::is_same_page(page.address(), &address) {
                page.load(address, cx);
            }
        });
    }

    fn follow_wanted(&mut self, cx: &mut Context<Self>) {
        let Some(wanted) = self.wanted() else {
            self.page = None;
            return;
        };
        if self.page.as_ref().is_some_and(|page| page.wanted == wanted) {
            return;
        }
        let pages = match self.address {
            Some(_) => Pages::Web,
            None => Pages::Document,
        };
        let view = cx.new(|_| PageView::new(wanted.clone(), pages));
        self.page = Some(Page {
            wanted,
            _opens: web::passes_on(&view, cx),
            view,
        });
    }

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
        self.follow_wanted(cx);
        cx.notify();
    }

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

    fn open_static(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(url) = self.static_build.as_deref().and_then(file_url) else {
            return;
        };
        if web::embedder(window, cx).is_ok() {
            self.static_opened = true;
            self.follow_wanted(cx);
            cx.notify();
        } else {
            cx.open_url(&url);
        }
    }

    fn restart(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        self.preview_command.as_ref()?;
        let starting = self.starting;
        let tip = if starting {
            "Restarting"
        } else {
            "Restart the server"
        };
        let button = web::tool("preview-restart", tip, RESTART)
            .when(starting, |b| b.opacity(0.35).cursor_default())
            .when(!starting, |b| {
                b.on_click(cx.listener(|this, _, _, cx| this.start_preview(cx)))
            });
        Some(button.into_any_element())
    }
}

const RESTART: &str =
    r#"<rect x="4" y="5" width="16" height="6" rx="1.5"/><path d="M9 15.5l6 3.5-6 3.5z"/>"#;

fn page() -> gpui::Div {
    div().size_full().flex().flex_col().gap(px(10.)).p(px(24.))
}

impl Render for PreviewView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.address.is_none()
            && self.preview_command.is_some()
            && !self.starting
            && !self.auto_tried
        {
            self.start_preview(cx);
        }
        if let Some(view) = self.page().cloned() {
            return div()
                .size_full()
                .flex()
                .flex_col()
                .child(web::toolbar(&view, self.restart(cx), cx))
                .child(div().flex_1().min_h_0().child(view))
                .into_any_element();
        }
        self.without_page(cx)
    }
}

impl PreviewView {
    fn without_page(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        if self.starting {
            return {
                let label = self
                    .preview_command
                    .as_ref()
                    .map(|c| format!("Starting preview ({})…", c.command))
                    .unwrap_or_else(|| "Starting preview…".into());
                page()
                    .child(
                        div()
                            .text_size(px(theme::TEXT))
                            .text_color(theme::muted())
                            .child(label),
                    )
                    .into_any_element()
            };
        }
        if self.preview_command.is_some() {
            return {
                let cmd = self
                    .preview_command
                    .as_ref()
                    .map(|c| c.command.clone())
                    .unwrap_or_default();
                let err = self.start_error.clone();
                page()
                    .child(
                        div()
                            .text_size(px(theme::TEXT))
                            .text_color(theme::muted())
                            .child(format!("Preview server is stopped ({cmd}).")),
                    )
                    .when_some(err, |d, err| {
                        d.child(
                            div()
                                .text_size(px(theme::SMALL))
                                .text_color(theme::error())
                                .child(err),
                        )
                    })
                    .child(
                        div().mt(px(6.)).child(
                            widgets::button("preview-start", "Start preview")
                                .debug_selector(|| "preview-start".into())
                                .on_click(cx.listener(|this, _, _, cx| this.start_preview(cx))),
                        ),
                    )
                    .into_any_element()
            };
        }
        match self.static_build.clone() {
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
                    .when(!self.environments.is_empty(), |d| {
                        d.child(
                            div()
                                .mt(px(12.))
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_size(px(theme::TINY))
                                        .text_color(theme::dim())
                                        .child("ENVIRONMENTS"),
                                )
                                .children(self.environments.iter().enumerate().map(|(n, env)| {
                                    let kind = match &env.kind {
                                        EnvironmentKind::Local { .. } => "Local",
                                        EnvironmentKind::Homebox { .. } => "Homebox",
                                    };
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap(px(6.))
                                        .text_size(px(theme::SMALL))
                                        .text_color(theme::muted())
                                        .child(format!(
                                            "{} ({kind}, {:?}, {:?})",
                                            env.name, env.purpose, env.status
                                        ))
                                        .children(env.url.clone().map(|url| {
                                            web::address_link(("env-url", n), url, cx)
                                        }))
                                })),
                        )
                    })
                    .into_any_element(),
            }
    }
}
