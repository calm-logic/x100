pub mod document;
pub mod folders;
pub mod pdf;
pub mod picture;
pub mod reveal;
pub mod table;
pub mod text;
pub mod video;

use gpui::{
    AnyElement, ClipboardItem, Context, Div, Entity, EventEmitter, FocusHandle, MouseDownEvent,
    SharedString, Subscription, Task, Window, div, prelude::*,
};
use x100_client::file_links::{self, origin};
use x100_client::{Client, ClientError};
use x100_core::id::ProjectId;
use x100_core::repo_file::{self, FileKind};
use x100_core::spec;
use x100_preview::Pages;
use x100_proto::{ErrorCode, FileFrom, FoundPath, PathContent, ReadFrom, ReadPath, RpcError};

use crate::chat::{self, icons};
use crate::found::{At, FileTarget};
use crate::git::{self, GitPlace};
use crate::session::{Session, SessionEvent};
use crate::tabs::{self, Open};
use crate::web::{self, PageHelper, PageView};
use crate::zoom::px;
use crate::{refs, theme, widgets, words};
use document::Document;
use folders::{FolderPicker, Picked};
use reveal::Way;

#[derive(Clone)]
pub struct Loaded {
    pub path: String,
    pub absolute: Option<String>,
    pub origin: String,
    pub read_from: Option<ReadFrom>,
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
    Media,
}

impl EventEmitter<FileEvent> for FileView {}
impl EventEmitter<Open> for FileView {}

pub enum Body {
    Text(Entity<text::TextView>),
    Markdown(Document, Entity<text::TextView>),
    Table(Entity<table::TableView>),
    Html(Entity<PageView>, Entity<text::TextView>),
    Card,
    Failed(String),
}

enum State {
    Loading,
    Refused(String),
    Media(Box<Loaded>),
    Ready(Box<Loaded>, Body),
}

struct Browsing {
    folder: String,
    picker: Entity<FolderPicker>,
    previous: Option<FocusHandle>,
    _picked: Subscription,
}

pub struct FileView {
    session: Entity<Session>,
    target: FileTarget,
    browsing: Option<Browsing>,
    state: State,
    source: bool,
    stale: bool,
    turning: bool,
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
            browsing: None,
            state: State::Loading,
            stale: false,
            turning: true,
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

    pub fn media(&self) -> Option<&Loaded> {
        match &self.state {
            State::Media(loaded) => Some(loaded),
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

    pub fn folder_picker(&self) -> Option<&Entity<FolderPicker>> {
        self.browsing.as_ref().map(|b| &b.picker)
    }

    fn browse(&mut self, folder: String, window: &mut Window, cx: &mut Context<Self>) {
        let FileTarget::Repo { project, found, .. } = &self.target else {
            return;
        };
        let project = *project;
        let (path, from) = match self.loaded() {
            Some(Loaded {
                path,
                read_from: Some(read_from),
                ..
            }) => (path, read_from.place()),
            _ => (&found.path, found.from),
        };
        let prefer = path
            .strip_prefix(folder.as_str())
            .map(|rest| rest.trim_start_matches('/'))
            .and_then(|rest| rest.split('/').next())
            .map(str::to_owned);
        let session = self.session.clone();
        let picker =
            cx.new(|cx| FolderPicker::new(session, project, from, folder.clone(), prefer, cx));
        let picked = cx.subscribe_in(&picker, window, |this, _, picked: &Picked, window, cx| {
            this.dismiss(window, cx);
            if let Picked::File(found) = picked {
                cx.emit(Open::File(FileTarget::Repo {
                    project: this.target.project(),
                    found: found.clone(),
                    at: None,
                    picked: true,
                }));
            }
        });
        let previous = window.focused(cx);
        let focus = picker.read(cx).focus().clone();
        window.focus(&focus, cx);
        self.browsing = Some(Browsing {
            folder,
            picker,
            previous,
            _picked: picked,
        });
        cx.notify();
    }

    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(browsing) = self.browsing.take() else {
            return;
        };
        let had_focus = browsing
            .picker
            .read(cx)
            .focus()
            .contains_focused(window, cx);
        if let (true, Some(previous)) = (had_focus, browsing.previous) {
            window.focus(&previous, cx);
        }
        cx.notify();
    }

    pub fn turn_to(&mut self, target: FileTarget, cx: &mut Context<Self>) {
        self.browsing = None;
        self.turning = target.at().is_some();
        self.stale = true;
        match target.at() {
            Some(At::Line(_)) => self.source = true,
            Some(At::Heading(_)) => self.source = false,
            None => {}
        }
        self.target = target;
        self.arrive(cx);
        cx.notify();
    }

    fn arrive(&mut self, cx: &mut Context<Self>) {
        let State::Ready(loaded, body) = &mut self.state else {
            return;
        };
        match (self.target.at(), body) {
            (
                Some(At::Line(line)),
                Body::Text(text) | Body::Markdown(_, text) | Body::Html(_, text),
            ) => text.update(cx, |t, cx| t.go_to(Some(*line), cx)),
            (Some(At::Heading(heading)), Body::Markdown(document, _)) => {
                document.turn_to(&String::from_utf8_lossy(&loaded.data), heading);
            }
            _ => {}
        }
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.stale = false;
        let client = self.session.read(cx).client().clone();
        let target = self.target.clone();
        let held = self.loaded().map_or(0, |l| l.data.len());
        let turning = self.turning;
        self._load = Some(cx.spawn(async move |this, cx| {
            let read = match &target {
                FileTarget::Repo {
                    project,
                    found,
                    at,
                    picked,
                } => {
                    let heading = match at {
                        Some(At::Heading(heading)) if turning => Some(heading.as_str()),
                        _ => None,
                    };
                    read_path(&client, *project, found, *picked, held, heading)
                        .await
                        .map(Read::Path)
                }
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
                if !v.stale && std::mem::take(&mut v.turning) {
                    v.arrive(cx);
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

    fn origin_of(&self, c: &PathContent, cx: &gpui::App) -> String {
        self.session
            .read(cx)
            .project(self.target.project(), |p, _| origin(&c.read_from, Some(p)))
            .unwrap_or_else(|| origin(&c.read_from, None))
    }

    fn ready(&mut self, read: Read, cx: &mut Context<Self>) {
        let loaded = match read {
            Read::Path(c) => Loaded {
                next: NextPage::after(&c),
                origin: self.origin_of(&c, cx),
                read_from: Some(c.read_from),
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
                    read_from: None,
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
            self.state = State::Media(Box::new(loaded));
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
        let is_changed = held.size != read.size || held.data != read.data;
        if is_changed && !matches!(body, Body::Text(_) | Body::Markdown(..)) {
            return false;
        }
        held.origin.clone_from(&read.origin);
        held.read_from.clone_from(&read.read_from);
        held.absolute.clone_from(&read.absolute);
        held.next = read.next;
        if is_changed {
            held.size = read.size;
            held.data.clone_from(&read.data);
        }
        let text = String::from_utf8_lossy(&held.data).into_owned();
        if let (true, Body::Text(source) | Body::Markdown(_, source)) = (is_changed, &*body) {
            source.update(cx, |s, cx| s.replace(&text, cx));
        }
        if let Body::Markdown(document, _) = body {
            let parsed = refs::parse_document(&self.session, &self.target, &text, cx);
            if *document.markdown() != parsed {
                document.replace(parsed);
            }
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
                Document::new(refs::parse_document(
                    &self.session,
                    &self.target,
                    &text(),
                    cx,
                )),
                source(cx, line),
            ),
            FileKind::Csv | FileKind::Tsv => {
                match table::parse(&loaded.data, loaded.kind == FileKind::Tsv, true) {
                    Ok(t) => Body::Table(cx.new(|_| table::TableView::new(t, more))),
                    Err(e) => Body::Failed(format!("could not read the table: {e}")),
                }
            }
            FileKind::Html => {
                let Some(page) = html_page(&loaded.path, &loaded.data, cx) else {
                    return Body::Text(source(cx, line));
                };
                Body::Html(page, source(cx, line))
            }
            FileKind::Image | FileKind::Pdf | FileKind::Video | FileKind::Other => Body::Card,
        }
    }

    pub fn load_more(&mut self, cx: &mut Context<Self>) {
        if self.turning && matches!(self.target.at(), Some(At::Heading(_))) {
            return;
        }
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

    fn more(&mut self, c: PathContent, cx: &mut Context<Self>) {
        let now = self.origin_of(&c, cx);
        let State::Ready(loaded, body) = &mut self.state else {
            return;
        };
        if loaded.origin != now {
            return self.load(cx);
        }
        loaded.next = NextPage::after(&c);
        let still = loaded.next.is_some();
        match body {
            Body::Table(view) => {
                loaded.data.extend_from_slice(&c.data.0);
                if let Ok(t) = table::parse(&c.data.0, loaded.kind == FileKind::Tsv, false) {
                    view.update(cx, |v, cx| v.add(t, still, cx));
                }
            }
            Body::Text(source) => {
                loaded.data.extend_from_slice(&c.data.0);
                let text = String::from_utf8_lossy(&loaded.data).into_owned();
                source.update(cx, |s, cx| s.replace(&text, cx));
            }
            Body::Markdown(document, source) => {
                loaded.data.extend_from_slice(&c.data.0);
                let text = String::from_utf8_lossy(&loaded.data).into_owned();
                source.update(cx, |s, cx| s.replace(&text, cx));
                document.replace(refs::parse_document(&self.session, &self.target, &text, cx));
            }
            Body::Html(page, source) => {
                loaded.data.extend_from_slice(&c.data.0);
                let text = String::from_utf8_lossy(&loaded.data).into_owned();
                source.update(cx, |s, cx| s.replace(&text, cx));
                if let Some(whole) = html_page(&loaded.path, &loaded.data, cx) {
                    *page = whole;
                }
            }
            _ => {}
        }
        cx.notify();
    }

    fn path_line(&self, cx: &Context<Self>) -> Div {
        let path = match (self.loaded(), &self.target) {
            (Some(loaded), _) => loaded.path.as_str(),
            (None, FileTarget::Repo { found, .. }) => found.path.as_str(),
            (None, FileTarget::Upload { .. }) => "file",
        };
        let line = div()
            .debug_selector(|| "file-path".into())
            .flex()
            .items_center()
            .text_size(px(theme::TEXT))
            .text_color(theme::text())
            .whitespace_nowrap();
        let name = |text: &str| {
            div()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .child(text.to_owned())
        };
        if matches!(self.target, FileTarget::Upload { .. }) {
            return line.child(name(path));
        }
        let folders = path.match_indices('/').map(|(end, _)| &path[..end]);
        let file = path.rsplit('/').next().unwrap_or(path);
        line.child(self.crumb(0, "", cx))
            .children(folders.enumerate().map(|(i, folder)| {
                div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .child(self.crumb(i + 1, folder, cx))
                    .child(div().flex_none().text_color(theme::dim()).child("/"))
            }))
            .child(name(file).pl(px(3.)))
    }

    fn crumb(&self, at: usize, folder: &str, cx: &Context<Self>) -> Div {
        let open = self.browsing.as_ref().filter(|b| b.folder == folder);
        let selector = format!("file-crumb:/{folder}");
        let tip = if folder.is_empty() {
            "Browse the project's files".to_owned()
        } else {
            format!("Browse {folder}")
        };
        let button = widgets::clickable_active(("file-crumb", at), open.is_some());
        let button = widgets::reachable(widgets::tipped(button, tip.into()))
            .debug_selector(move || selector)
            .aria_expanded(open.is_some())
            .min_w_0()
            .overflow_hidden()
            .text_ellipsis()
            .px(px(3.))
            .rounded(px(4.));
        let button = match folder.rsplit('/').next().filter(|name| !name.is_empty()) {
            Some(name) => button.child(name.to_owned()),
            None => button.child(icons::drawn(icons::FOLDER, 14.)),
        };
        let folder = folder.to_owned();
        let button = button.when(open.is_none(), |d| {
            d.on_click(cx.listener(move |this, _, window, cx| {
                this.browse(folder.clone(), window, cx);
            }))
        });
        let picker = open.map(|b| {
            chat::popover(
                chat::Side::Below,
                b.picker.clone(),
                cx.listener(|this, _: &MouseDownEvent, window, cx| this.dismiss(window, cx)),
            )
        });
        div().relative().min_w_0().child(button).children(picker)
    }

    fn origin_line(&self, cx: &Context<Self>) -> Div {
        let line = div()
            .debug_selector(|| "file-origin".into())
            .flex()
            .items_center()
            .gap(px(4.))
            .text_size(px(theme::TINY))
            .text_color(theme::muted());
        let Some(loaded) = self.loaded() else {
            return line.child("");
        };
        let Some(ReadFrom::Main { commit }) = &loaded.read_from else {
            return line.child(loaded.origin.clone());
        };
        let link = |id: &'static str, tip: SharedString, text: String, place: GitPlace| {
            widgets::reachable(widgets::tipped(widgets::clickable(id), tip))
                .debug_selector(move || id.into())
                .border_b_1()
                .border_color(theme::dim())
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(Open::Git(place.clone()))))
                .child(text)
        };
        let short = git::short(commit).to_owned();
        line.child(link(
            "file-origin-main",
            "Open the Git history of main".into(),
            "main".into(),
            GitPlace::History,
        ))
        .child("at")
        .child(link(
            "file-origin-commit",
            format!("Open commit {short}").into(),
            short,
            GitPlace::Commit(commit.clone()),
        ))
    }

    fn header(&self, cx: &mut Context<Self>) -> AnyElement {
        let has_source = matches!(self.body(), Some(Body::Markdown(..) | Body::Html(..)));
        let loaded = self.loaded().is_some();
        let icon = |id: &'static str, tip: &'static str, on: bool, paths: &'static str| {
            widgets::icon_button(id, tip, on)
                .debug_selector(move || id.into())
                .child(icons::drawn(paths, 15.))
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
                    .child(self.path_line(cx))
                    .child(self.origin_line(cx)),
            )
            .when(has_source, |d| {
                d.child(
                    icon("file-source", "Show the source", self.source, icons::SOURCE).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.source = !this.source;
                            cx.notify();
                        }),
                    ),
                )
            })
            .child(
                icon("file-copy-path", "Copy the path", false, icons::COPY)
                    .on_click(cx.listener(|this, _, _, cx| this.copy_path(cx))),
            )
            .when(loaded, |d| {
                d.child(
                    icon("file-show-folder", "Show in folder", false, icons::FOLDER)
                        .on_click(cx.listener(|this, _, _, cx| this.reveal(Way::ShowInFolder, cx))),
                )
                .child(
                    icon(
                        "file-open-system",
                        "Open with the system's app",
                        false,
                        icons::OPEN,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.reveal(Way::OpenWithSystem, cx))),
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

    fn body_element(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (loaded, body) = match &mut self.state {
            State::Loading | State::Media(_) => {
                return note("Reading the file\u{2026}", theme::muted());
            }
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
            Body::Markdown(document, _) => document.draw(tabs::opens_refs(cx), cx),
            Body::Table(view) => view.clone().into_any_element(),
            Body::Html(_, source) if self.source => source.clone().into_any_element(),
            Body::Html(page, source) => {
                let is_here = cx.try_global::<PageHelper>().is_some();
                if is_here && !page.read(cx).is_unable() {
                    return page.clone().into_any_element();
                }
                source_instead(page, source)
            }
            Body::Card if loaded.kind == FileKind::Other => Self::card(loaded, None),
            Body::Card => Self::card(
                loaded,
                Some("This file is larger than x100 previews. Open it with the system's app."),
            ),
            Body::Failed(why) => Self::card(loaded, Some(why)),
        }
    }
}

fn html_page(name: &str, data: &[u8], cx: &mut Context<FileView>) -> Option<Entity<PageView>> {
    let html = reveal::offline_html(&String::from_utf8_lossy(data));
    let path = reveal::temp_file(name, html.as_bytes())
        .inspect_err(|e| log::warn!("could not write {name} to show it: {e}"))
        .ok()?;
    let url = url::Url::from_file_path(path).ok()?;
    let page = cx.new(|_| PageView::new(url, Pages::Document));
    web::passes_on(&page, cx).detach();
    Some(page)
}

fn source_instead(page: &Entity<PageView>, source: &Entity<text::TextView>) -> AnyElement {
    let page = page.clone();
    div()
        .debug_selector(|| "file-html-fallback".into())
        .size_full()
        .flex()
        .flex_col()
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(12.))
                .py(px(8.))
                .border_b_1()
                .border_color(theme::line())
                .child(
                    div()
                        .flex_1()
                        .text_size(px(theme::SMALL))
                        .text_color(theme::muted())
                        .child(
                            "This window cannot draw web pages here, so this is the page's source.",
                        ),
                )
                .child(
                    web::tool("file-html-open", "Open in your browser", web::OUTSIDE)
                        .on_click(move |_, _, cx| page.update(cx, |p, cx| p.open_outside(cx))),
                ),
        )
        .child(div().flex_1().min_h_0().child(source.clone()))
        .into_any_element()
}

enum Read {
    Path(x100_proto::PathContent),
    Upload(x100_core::file::FileRef, Vec<u8>),
}

pub(crate) async fn read_start(
    client: &Client,
    project: ProjectId,
    found: &FoundPath,
    picked: bool,
) -> Result<PathContent, ClientError> {
    let read = client
        .request(ReadPath {
            project,
            path: found.path.clone(),
            from: found.from,
            offset: 0,
        })
        .await?;
    if picked && read.read_from.place() != found.from {
        let gone = format!("the worktree no longer has {}", found.path);
        return Err(RpcError::new(ErrorCode::NotFound, gone).into());
    }
    Ok(read)
}

async fn read_path(
    client: &Client,
    project: ProjectId,
    found: &FoundPath,
    picked: bool,
    at_least: usize,
    heading: Option<&str>,
) -> Result<PathContent, ClientError> {
    let read = |from, offset| {
        client.request(ReadPath {
            project,
            path: found.path.clone(),
            from,
            offset,
        })
    };
    let mut whole = read_start(client, project, found, picked).await?;
    let heading = heading
        .filter(|_| whole.kind == FileKind::Markdown)
        .map(str::to_lowercase);
    while whole.cut {
        if whole.data.0.len() >= at_least
            && heading.as_ref().is_none_or(|anchor| {
                whole.data.0.ends_with(b"\n")
                    && spec::headings(&String::from_utf8_lossy(&whole.data.0))
                        .iter()
                        .any(|heading| &heading.anchor == anchor)
            })
        {
            break;
        }
        let next = read(whole.read_from.place(), whole.data.0.len() as u64).await?;
        if next.read_from != whole.read_from || next.data.0.is_empty() {
            break;
        }
        whole.data.0.extend(next.data.0);
        whole.cut = next.cut;
    }
    Ok(whole)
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
        if matches!(self.state, State::Media(_)) {
            cx.emit(FileEvent::Media);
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
                        widgets::icon_button("file-more", "Read the next part", false)
                            .debug_selector(|| "file-more".into())
                            .child(icons::drawn(icons::DOWN, 15.))
                            .on_click(cx.listener(|this, _, _, cx| this.load_more(cx))),
                    ),
                )
            })
    }
}
