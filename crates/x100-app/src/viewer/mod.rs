pub mod pdf;
pub mod picture;
pub mod reveal;
pub mod table;
pub mod text;
pub mod video;
pub mod web;

use gpui::{
    AnyElement, ClipboardItem, Context, Entity, EventEmitter, SharedString, Subscription, Task,
    Window, div, prelude::*,
};
use x100_client::ClientError;
use x100_client::file_links::{self, origin};
use x100_core::repo_file::{self, FileKind};
use x100_proto::{FileFrom, PathContent, ReadPath};

use crate::found::FileTarget;
use crate::markdown::Markdown;
use crate::session::{Session, SessionEvent};
use crate::tabs::{self, Open};
use crate::zoom::px;
use crate::{refs, theme, widgets, words};
use reveal::Way;

#[derive(Clone)]
pub struct Loaded {
    pub path: String,
    pub absolute: Option<String>,
    pub origin: String,
    pub size: u64,
    pub kind: FileKind,
    pub media_type: String,
    pub data: Vec<u8>,
    pub next: Option<NextPage>,
}

#[derive(Debug, Clone, Copy)]
pub struct NextPage {
    from: FileFrom,
    offset: u64,
}

impl NextPage {
    fn after(c: &PathContent) -> Option<Self> {
        c.cut.then(|| Self {
            from: c.read_from.place(),
            offset: c.offset + c.data.0.len() as u64,
        })
    }
}

pub enum FileEvent {
    PromoteMedia(Loaded),
}

impl EventEmitter<FileEvent> for FileView {}
impl EventEmitter<Open> for FileView {}

pub enum Body {
    Text(Entity<text::TextView>),
    Markdown(Markdown, Entity<text::TextView>),
    Table(Entity<table::TableView>),
    Html(Entity<web::WebPage>, Entity<text::TextView>),
    Card,
    Failed(String),
}

enum State {
    Loading,
    Refused(String),
    Ready(Box<Loaded>, Body),
}

pub struct FileView {
    session: Entity<Session>,
    target: FileTarget,
    state: State,
    source: bool,
    stale: bool,
    _load: Option<Task<()>>,
    _subscription: Subscription,
}

impl FileView {
    pub fn new(session: Entity<Session>, target: FileTarget, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| match event {
            SessionEvent::FilesMoved(moved) if moved.reaches(this.target.project()) => {
                this.stale = true;
                cx.notify();
            }
            _ => {}
        });
        let mut view = Self {
            session,
            source: target.line().is_some(),
            target,
            state: State::Loading,
            stale: false,
            _load: None,
            _subscription: subscription,
        };
        view.load(cx);
        view
    }

    pub fn target(&self) -> &FileTarget {
        &self.target
    }

    pub fn loaded(&self) -> Option<&Loaded> {
        match &self.state {
            State::Ready(loaded, _) => Some(loaded),
            _ => None,
        }
    }

    pub fn body(&self) -> Option<&Body> {
        match &self.state {
            State::Ready(_, body) => Some(body),
            _ => None,
        }
    }

    pub fn refused(&self) -> Option<&str> {
        match &self.state {
            State::Refused(why) => Some(why),
            _ => None,
        }
    }

    pub fn showing_source(&self) -> bool {
        self.source
    }

    pub fn turn_to(&mut self, target: FileTarget, cx: &mut Context<Self>) {
        let line = target.line();
        let is_moved = self.target.clone().without_line() != target.clone().without_line();
        self.target = target;
        if line.is_some() {
            self.source = true;
            if let State::Ready(
                _,
                Body::Text(text) | Body::Markdown(_, text) | Body::Html(_, text),
            ) = &self.state
            {
                text.update(cx, |t, cx| t.go_to(line, cx));
            }
        }
        if is_moved {
            self.load(cx);
        }
        cx.notify();
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.stale = false;
        let client = self.session.read(cx).client().clone();
        let target = self.target.clone();
        self._load = Some(cx.spawn(async move |this, cx| {
            let read = match &target {
                FileTarget::Repo { project, found, .. } => client
                    .request(ReadPath {
                        project: *project,
                        path: found.path.clone(),
                        from: found.from,
                        offset: 0,
                    })
                    .await
                    .map(Read::Path),
                FileTarget::Upload { project, file } => client
                    .read_file(*project, *file)
                    .await
                    .map(|(file, data)| Read::Upload(file, data)),
            };
            let _ = this.update(cx, |v, cx| {
                match read {
                    Ok(read) => v.ready(read, cx),
                    Err(e) => v.refuse(&e),
                }
                cx.notify();
            });
        }));
    }

    fn refuse(&mut self, e: &ClientError) {
        let is_answer = matches!(e, ClientError::Rpc(_));
        if is_answer || self.loaded().is_none() {
            self.state = State::Refused(file_links::refusal(e));
        }
    }

    fn ready(&mut self, read: Read, cx: &mut Context<Self>) {
        let project = self.target.project();
        let loaded = match read {
            Read::Path(c) => Loaded {
                next: NextPage::after(&c),
                origin: self
                    .session
                    .read(cx)
                    .project(project, |p, _| origin(&c.read_from, Some(p)))
                    .unwrap_or_else(|| origin(&c.read_from, None)),
                path: c.path,
                absolute: Some(c.absolute),
                size: c.size,
                kind: c.kind,
                media_type: c.media_type,
                data: c.data.0,
            },
            Read::Upload(file, data) => {
                let sniffed = repo_file::sniff(&file.name, &data);
                Loaded {
                    origin: "uploaded to x100".into(),
                    path: file.name,
                    absolute: None,
                    size: file.size,
                    kind: sniffed.kind,
                    media_type: sniffed.media_type.into(),
                    next: None,
                    data,
                }
            }
        };
        if loaded.kind.is_media() {
            cx.emit(FileEvent::PromoteMedia(loaded));
            return;
        }
        if self.keep(&loaded, cx) {
            return;
        }
        let body = self.body_of(&loaded, cx);
        self.state = State::Ready(Box::new(loaded), body);
    }

    fn keep(&mut self, read: &Loaded, cx: &mut Context<Self>) -> bool {
        let State::Ready(held, body) = &mut self.state else {
            return false;
        };
        if held.kind != read.kind || held.path != read.path {
            return false;
        }
        let is_changed = held.size != read.size || !held.data.starts_with(&read.data);
        if is_changed && !matches!(body, Body::Text(_) | Body::Markdown(..)) {
            return false;
        }
        held.origin.clone_from(&read.origin);
        held.absolute.clone_from(&read.absolute);
        if is_changed {
            held.size = read.size;
            held.next = read.next;
            held.data.clone_from(&read.data);
        }
        let text = String::from_utf8_lossy(&held.data).into_owned();
        if let (true, Body::Text(source) | Body::Markdown(_, source)) = (is_changed, &*body) {
            source.update(cx, |s, cx| s.replace(&text, cx));
        }
        if let Body::Markdown(parsed, _) = body {
            *parsed = markdown(&self.session, &self.target, &held.path, &text, cx);
        }
        true
    }

    fn body_of(&self, loaded: &Loaded, cx: &mut Context<Self>) -> Body {
        let text = || String::from_utf8_lossy(&loaded.data).into_owned();
        let source = |cx: &mut Context<Self>, line| {
            let (name, text) = (loaded.path.clone(), text());
            cx.new(|cx| text::TextView::new(&name, &text, line, cx))
        };
        let line = self.target.line();
        let more = loaded.next.is_some();
        match loaded.kind {
            FileKind::Text => Body::Text(source(cx, line)),
            FileKind::Markdown => Body::Markdown(
                markdown(&self.session, &self.target, &loaded.path, &text(), cx),
                source(cx, line),
            ),
            FileKind::Csv | FileKind::Tsv => {
                match table::parse(&loaded.data, loaded.kind == FileKind::Tsv, true) {
                    Ok(t) => Body::Table(cx.new(|_| table::TableView::new(t, more))),
                    Err(e) => Body::Failed(format!("could not read the table: {e}")),
                }
            }
            FileKind::Html => {
                let page = cx.new(|_| web::WebPage::new(&loaded.path, &loaded.data));
                cx.observe(&page, |_, _, cx| cx.notify()).detach();
                Body::Html(page, source(cx, line))
            }
            FileKind::Image | FileKind::Pdf | FileKind::Video | FileKind::Other => Body::Card,
        }
    }

    pub fn load_more(&mut self, cx: &mut Context<Self>) {
        let (FileTarget::Repo { project, found, .. }, State::Ready(loaded, _)) =
            (&self.target, &self.state)
        else {
            return;
        };
        let Some(next) = loaded.next else { return };
        let (client, project, found) = (
            self.session.read(cx).client().clone(),
            *project,
            found.clone(),
        );
        self._load = Some(cx.spawn(async move |this, cx| {
            let read = client
                .request(ReadPath {
                    project,
                    path: found.path,
                    from: next.from,
                    offset: next.offset,
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                if let Ok(c) = read {
                    v.more(c, cx);
                }
            });
        }));
    }

    pub fn hide(&mut self, cx: &mut Context<Self>) {
        if let State::Ready(_, Body::Html(page, _)) = &self.state {
            page.update(cx, |p, _| p.hide());
        }
    }

    fn more(&mut self, c: PathContent, cx: &mut Context<Self>) {
        let State::Ready(loaded, body) = &mut self.state else {
            return;
        };
        loaded.next = NextPage::after(&c);
        let still = loaded.next.is_some();
        match body {
            Body::Table(view) => {
                if let Ok(t) = table::parse(&c.data.0, loaded.kind == FileKind::Tsv, false) {
                    view.update(cx, |v, cx| v.add(t, still, cx));
                }
            }
            Body::Text(source) => {
                loaded.data.extend_from_slice(&c.data.0);
                let text = String::from_utf8_lossy(&loaded.data).into_owned();
                source.update(cx, |s, cx| s.replace(&text, cx));
            }
            Body::Markdown(parsed, source) => {
                loaded.data.extend_from_slice(&c.data.0);
                let text = String::from_utf8_lossy(&loaded.data).into_owned();
                source.update(cx, |s, cx| s.replace(&text, cx));
                *parsed = markdown(&self.session, &self.target, &loaded.path, &text, cx);
            }
            Body::Html(old_page, _) => {
                old_page.update(cx, |p, _| p.hide());
                loaded.data.extend_from_slice(&c.data.0);
                let (name, text) = (
                    loaded.path.clone(),
                    String::from_utf8_lossy(&loaded.data).into_owned(),
                );
                let page = cx.new(|_| web::WebPage::new(&name, &loaded.data));
                cx.observe(&page, |_, _, cx| cx.notify()).detach();
                let source = cx.new(|cx| text::TextView::new(&name, &text, None, cx));
                *body = Body::Html(page, source);
            }
            _ => {}
        }
        cx.notify();
    }

    fn header(&self, cx: &mut Context<Self>) -> AnyElement {
        let (path, origin) = match &self.state {
            State::Ready(l, _) => (l.path.clone(), l.origin.clone()),
            _ => match &self.target {
                FileTarget::Repo { found, .. } => (found.path.clone(), String::new()),
                FileTarget::Upload { .. } => ("file".into(), String::new()),
            },
        };
        let has_source = matches!(self.body(), Some(Body::Markdown(..) | Body::Html(..)));
        let loaded = self.loaded().is_some();
        let icon = |id: &'static str, tip: &'static str, glyph: &'static str| {
            widgets::icon_button(id, tip, false)
                .debug_selector(move || id.into())
                .text_size(px(theme::SMALL))
                .text_color(theme::muted())
                .child(glyph)
        };
        div()
            .debug_selector(|| "file-header".into())
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(12.))
            .py(px(8.))
            .border_b_1()
            .border_color(theme::line())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .debug_selector(|| "file-path".into())
                            .text_size(px(theme::TEXT))
                            .text_color(theme::text())
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(path),
                    )
                    .child(
                        div()
                            .debug_selector(|| "file-origin".into())
                            .text_size(px(theme::TINY))
                            .text_color(theme::muted())
                            .child(origin),
                    ),
            )
            .when(has_source, |d| {
                d.child(
                    icon("file-source", "Show the source", "</>")
                        .when(self.source, |b| b.bg(theme::selected()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.source = !this.source;
                            if this.source {
                                this.hide(cx);
                            }
                            cx.notify();
                        })),
                )
            })
            .child(
                icon("file-copy-path", "Copy the path", "\u{2398}")
                    .on_click(cx.listener(|this, _, _, cx| this.copy_path(cx))),
            )
            .when(loaded, |d| {
                d.child(
                    icon("file-show-folder", "Show in folder", "\u{1f5c1}")
                        .on_click(cx.listener(|this, _, _, cx| this.reveal(Way::ShowInFolder, cx))),
                )
                .child(
                    icon("file-open-system", "Open with the system's app", "\u{2197}").on_click(
                        cx.listener(|this, _, _, cx| this.reveal(Way::OpenWithSystem, cx)),
                    ),
                )
            })
            .into_any_element()
    }

    pub fn path_to_copy(&self) -> String {
        match (self.loaded(), &self.target) {
            (Some(l), _) => l.absolute.clone().unwrap_or_else(|| l.path.clone()),
            (None, FileTarget::Repo { found, .. }) => found.path.clone(),
            (None, FileTarget::Upload { file, .. }) => file.to_string(),
        }
    }

    fn copy_path(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.path_to_copy()));
    }

    fn reveal(&mut self, way: Way, cx: &mut Context<Self>) {
        let Some(l) = self.loaded() else { return };
        match &l.absolute {
            Some(absolute) => reveal::daemon_file(absolute.clone(), way, cx),
            None => reveal::bytes(&l.path, &l.data, way, cx),
        }
    }

    fn card(loaded: &Loaded, why: Option<&str>) -> AnyElement {
        div()
            .debug_selector(|| "file-card".into())
            .m(px(16.))
            .p(px(16.))
            .rounded(px(10.))
            .bg(theme::raised())
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(theme::TEXT))
                    .text_color(theme::text())
                    .child(loaded.path.rsplit('/').next().unwrap_or(&loaded.path).to_owned()),
            )
            .child(
                div()
                    .text_size(px(theme::SMALL))
                    .text_color(theme::muted())
                    .child(format!(
                        "{} · {} · {}",
                        words::kind(&loaded.media_type),
                        words::size(loaded.size),
                        loaded.media_type
                    )),
            )
            .child(
                div()
                    .mt(px(6.))
                    .text_size(px(theme::SMALL))
                    .text_color(theme::dim())
                    .child(why.unwrap_or(
                        "x100 has no preview for this kind of file. Open it with the system's app, \
                         or show it in its folder, with the buttons above.",
                    ).to_owned()),
            )
            .into_any_element()
    }

    fn body_element(&self, cx: &mut Context<Self>) -> AnyElement {
        let (loaded, body) = match &self.state {
            State::Loading => return note("Reading the file\u{2026}", theme::muted()),
            State::Refused(why) => {
                return div()
                    .debug_selector(|| "file-refused".into())
                    .child(note(why, theme::error()))
                    .into_any_element();
            }
            State::Ready(loaded, body) => (loaded, body),
        };
        match body {
            Body::Text(view) => view.clone().into_any_element(),
            Body::Markdown(_, source) if self.source => source.clone().into_any_element(),
            Body::Markdown(md, _) => div()
                .id("file-markdown")
                .debug_selector(|| "file-markdown".into())
                .size_full()
                .overflow_y_scroll()
                .p(px(16.))
                .text_size(px(theme::TEXT))
                .text_color(theme::body())
                .child(md.render_with_refs(
                    &SharedString::from("file-md"),
                    tabs::opens_refs(cx),
                ))
                .into_any_element(),
            Body::Table(view) => view.clone().into_any_element(),
            Body::Html(_, source) if self.source => source.clone().into_any_element(),
            Body::Html(page, source) => web::shown(page, source, cx),
            Body::Card if loaded.kind == FileKind::Other => Self::card(loaded, None),
            Body::Card => Self::card(
                loaded,
                Some("This file is larger than x100 previews. Open it with the system's app."),
            ),
            Body::Failed(why) => Self::card(loaded, Some(why)),
        }
    }
}

enum Read {
    Path(x100_proto::PathContent),
    Upload(x100_core::file::FileRef, Vec<u8>),
}

fn markdown(
    session: &Entity<Session>,
    target: &FileTarget,
    path: &str,
    text: &str,
    cx: &gpui::App,
) -> Markdown {
    let from = match target {
        FileTarget::Repo { found, .. } => found.from,
        FileTarget::Upload { .. } => FileFrom::Main,
    };
    refs::parse_document(session, target.project(), from, path, text, cx)
}

fn note(text: &str, colour: gpui::Rgba) -> AnyElement {
    div()
        .p(px(16.))
        .text_size(px(theme::TEXT))
        .text_color(colour)
        .child(text.to_owned())
        .into_any_element()
}

impl Render for FileView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.stale {
            self.load(cx);
        }
        let more = self.loaded().and_then(|l| l.next).is_some()
            && matches!(
                self.body(),
                Some(Body::Text(_) | Body::Table(_) | Body::Markdown(..) | Body::Html(..))
            );
        div()
            .debug_selector(|| "file-view".into())
            .size_full()
            .flex()
            .flex_col()
            .child(self.header(cx))
            .child(div().flex_1().min_h_0().child(self.body_element(cx)))
            .when(more, |d| {
                d.child(
                    div().flex_none().p(px(8.)).flex().justify_center().child(
                        widgets::button("file-more", "Read the next part")
                            .debug_selector(|| "file-more".into())
                            .on_click(cx.listener(|this, _, _, cx| this.load_more(cx))),
                    ),
                )
            })
    }
}
