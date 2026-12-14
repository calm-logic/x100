pub mod pdf;
pub mod picture;
pub mod reveal;
pub mod table;
pub mod text;
pub mod web;

use gpui::{
    AnyElement, ClipboardItem, Context, Entity, ObjectFit, SharedString, Task, Window, div, img,
    prelude::*,
};
use x100_client::file_links::{self, origin};
use x100_core::repo_file::{self, FileKind};
use x100_proto::ReadPath;

use crate::found::FileTarget;
use crate::markdown::Markdown;
use crate::session::Session;
use crate::zoom::px;
use crate::{theme, widgets, words};
use picture::Picture;
use reveal::Way;

pub struct Loaded {
    pub path: String,
    pub absolute: Option<String>,
    pub origin: String,
    pub size: u64,
    pub kind: FileKind,
    pub media_type: String,
    pub data: Vec<u8>,
    pub next: Option<u64>,
}

pub enum Body {
    Text(Entity<text::TextView>),
    Markdown(Markdown, Entity<text::TextView>),
    Image(Picture),
    Table(Entity<table::TableView>),
    Pdf(Entity<pdf::PdfView>),
    Html(Entity<web::WebPage>, Entity<text::TextView>),
    Card,
    Failed(String),
}

enum State {
    Loading,
    Refused(String),
    Ready(Loaded, Body),
}

pub struct FileView {
    session: Entity<Session>,
    target: FileTarget,
    state: State,
    source: bool,
    _load: Option<Task<()>>,
}

impl FileView {
    pub fn new(session: Entity<Session>, target: FileTarget, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            session,
            target,
            state: State::Loading,
            source: false,
            _load: None,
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

    fn load(&mut self, cx: &mut Context<Self>) {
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
                    Err(e) => v.state = State::Refused(file_links::refusal(&e)),
                }
                cx.notify();
            });
        }));
    }

    fn ready(&mut self, read: Read, cx: &mut Context<Self>) {
        let project = self.target.project();
        let loaded = match read {
            Read::Path(c) => Loaded {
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
                next: c.cut.then_some(c.offset + c.data.0.len() as u64),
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
        let body = self.body_of(&loaded, cx);
        self.state = State::Ready(loaded, body);
    }

    fn body_of(&self, loaded: &Loaded, cx: &mut Context<Self>) -> Body {
        let text = || String::from_utf8_lossy(&loaded.data).into_owned();
        let source = |cx: &mut Context<Self>, line| {
            let (name, text) = (loaded.path.clone(), text());
            cx.new(|cx| text::TextView::new(&name, &text, line, cx))
        };
        let more = loaded.next.is_some();
        match loaded.kind {
            FileKind::Text => Body::Text(source(cx, self.target.line())),
            FileKind::Markdown => Body::Markdown(Markdown::parse(&text()), source(cx, None)),
            FileKind::Csv | FileKind::Tsv => {
                match table::parse(&loaded.data, loaded.kind == FileKind::Tsv, true) {
                    Ok(t) => Body::Table(cx.new(|_| table::TableView::new(t, more))),
                    Err(e) => Body::Failed(format!("could not read the table: {e}")),
                }
            }
            FileKind::Html => {
                let page = cx.new(|_| web::WebPage::new(&loaded.path, &loaded.data));
                cx.observe(&page, |_, _, cx| cx.notify()).detach();
                Body::Html(page, source(cx, None))
            }
            FileKind::Image if loaded.data.is_empty() => Body::Card,
            FileKind::Image => {
                match picture::decode(&loaded.path, &loaded.media_type, &loaded.data) {
                    Ok(p) => Body::Image(p),
                    Err(e) => Body::Failed(e),
                }
            }
            FileKind::Pdf if loaded.data.is_empty() => Body::Card,
            FileKind::Pdf => {
                let (session, name, data) = (
                    self.session.clone(),
                    loaded.path.clone(),
                    loaded.data.clone(),
                );
                Body::Pdf(cx.new(|cx| pdf::PdfView::new(session, name, data, cx)))
            }
            FileKind::Other => Body::Card,
        }
    }

    pub fn load_more(&mut self, cx: &mut Context<Self>) {
        let (FileTarget::Repo { project, found, .. }, State::Ready(loaded, _)) =
            (&self.target, &self.state)
        else {
            return;
        };
        let Some(offset) = loaded.next else { return };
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
                    from: found.from,
                    offset,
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

    fn more(&mut self, c: x100_proto::PathContent, cx: &mut Context<Self>) {
        let State::Ready(loaded, body) = &mut self.state else {
            return;
        };
        loaded.next = c.cut.then_some(c.offset + c.data.0.len() as u64);
        let still = loaded.next.is_some();
        match body {
            Body::Table(view) => {
                if let Ok(t) = table::parse(&c.data.0, loaded.kind == FileKind::Tsv, false) {
                    view.update(cx, |v, cx| v.add(t, still, cx));
                }
            }
            Body::Text(_) => {
                loaded.data.extend_from_slice(&c.data.0);
                let (name, text, line) = (
                    loaded.path.clone(),
                    String::from_utf8_lossy(&loaded.data).into_owned(),
                    self.target.line(),
                );
                *body = Body::Text(cx.new(|cx| text::TextView::new(&name, &text, line, cx)));
            }
            Body::Markdown(..) => {
                loaded.data.extend_from_slice(&c.data.0);
                let (name, text) = (
                    loaded.path.clone(),
                    String::from_utf8_lossy(&loaded.data).into_owned(),
                );
                let source = cx.new(|cx| text::TextView::new(&name, &text, None, cx));
                *body = Body::Markdown(Markdown::parse(&text), source);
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
                .child(md.render(&SharedString::from("file-md")))
                .into_any_element(),
            Body::Image(picture) => {
                let (session, picture) = (self.session.clone(), picture.clone());
                div()
                    .id("file-image")
                    .debug_selector(|| "file-image".into())
                    .size_full()
                    .p(px(16.))
                    .cursor_pointer()
                    .child(
                        img(picture.image.clone())
                            .size_full()
                            .object_fit(ObjectFit::Contain),
                    )
                    .on_click(move |_, window, cx| {
                        crate::lightbox::open(&session, vec![picture.clone()], 0, window, cx)
                    })
                    .into_any_element()
            }
            Body::Table(view) => view.clone().into_any_element(),
            Body::Pdf(view) => view.clone().into_any_element(),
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
