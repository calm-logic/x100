use std::collections::HashMap;
use std::sync::Arc;

use gpui::{Context, Entity, EventEmitter, Image, ImageFormat, RenderImage, SharedString, Task};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::oneshot;
use x100_client::found_files::Moved;
use x100_client::waiting;
use x100_client::{Change, Client, ClientError};
use x100_core::fold::{DaemonState, ProjectPart, ProjectState, Waiting};
use x100_core::id::{FileId, ProjectId};

use crate::acknowledgement::Acknowledgements;

pub enum SessionEvent {
    Changed(Change),
    Selected,
    Preview,
    Open,
    FocusLead(ProjectId),
    Waiting,
    Stack(ProjectId, x100_core::fold::Key),
    Reveal(ProjectId),
    FilesMoved(Moved),
    Lightbox,
}

pub const SAY_WHY_AFTER: std::time::Duration = std::time::Duration::from_secs(3);

pub type Notifier = Arc<dyn Fn(String, String) + Send + Sync>;

pub const NOTIFICATIONS_ENV: &str = "X100_DESKTOP_NOTIFICATIONS";

pub fn notifications_allowed(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_none_or(|v| v != "off")
}

pub fn desktop() -> Notifier {
    if !notifications_allowed(std::env::var_os(NOTIFICATIONS_ENV).as_deref()) {
        log::info!("x100: {NOTIFICATIONS_ENV} is off, so no desktop notification is sent");
        return Arc::new(|_, _| {});
    }
    Arc::new(|title, body| {
        std::thread::spawn(move || {
            let shown = notify_rust::Notification::new()
                .appname("x100")
                .summary(&title)
                .body(&body)
                .show();
            if let Err(e) = shown {
                log::warn!("x100: a desktop notification could not be shown: {e}");
            }
        });
    })
}

enum Preview {
    Loading,
    Ready {
        image: Arc<Image>,
        still: Option<Arc<RenderImage>>,
        picture: Option<crate::viewer::picture::Picture>,
    },
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    Connecting,
    Up,
    Down,
    Failed(SharedString),
}

impl Link {
    fn after(&self, change: &Change) -> Option<Link> {
        match (change, self) {
            (_, Link::Failed(_)) => None,
            (Change::Reset, _) => Some(Link::Up),
            (Change::Connection { .. }, Link::Connecting) => None,
            (Change::Connection { connected }, _) => {
                Some(if *connected { Link::Up } else { Link::Down })
            }
            _ => None,
        }
    }
}

pub struct Session {
    client: Client,
    selected: Option<ProjectId>,
    pub(crate) choosing_project: bool,
    link: Link,
    previews: HashMap<FileId, Preview>,
    file_names: HashMap<FileId, String>,
    open: waiting::Open,
    pub(crate) acknowledgements: Acknowledgements,
    revealing: Option<ProjectId>,
    settings_open: bool,
    active: bool,
    notifier: Notifier,
    sent: Vec<(String, String)>,
    made: std::time::Instant,
    found: std::cell::RefCell<crate::found::Found>,
    lightbox: Option<Entity<crate::lightbox::Lightbox>>,
    pictures:
        HashMap<crate::found::FileTarget, Option<Result<crate::viewer::picture::Picture, String>>>,
    _pump: Task<()>,
    _finder: Task<()>,
}

impl EventEmitter<SessionEvent> for Session {}

impl Session {
    pub fn with_notifier(client: Client, notifier: Notifier, cx: &mut Context<Self>) -> Self {
        let mut session = Self::new(client, Link::Connecting, notifier, cx);
        session.hold();
        session
    }

    pub fn connecting(
        client: Client,
        ready: oneshot::Receiver<Result<(), ClientError>>,
        notifier: Notifier,
        failed: std::rc::Rc<std::cell::Cell<bool>>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.spawn(async move |this, cx| {
            let why = match ready.await {
                Ok(Ok(())) => {
                    let _ = this.update(cx, |s, cx| {
                        if s.hold() {
                            s.held(cx);
                        }
                    });
                    return;
                }
                Ok(Err(ClientError::Mismatch(m))) => crate::other_build::says(&m),
                Ok(Err(e)) => format!("Could not reach the daemon: {e}."),
                Err(_) => "The connection to the daemon stopped before it answered.".into(),
            };
            eprintln!("x100-app: {why}");
            failed.set(true);
            let _ = this.update(cx, |s, cx| {
                s.link = Link::Failed(why.into());
                cx.emit(SessionEvent::Changed(Change::Connection {
                    connected: false,
                }));
            });
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(1))
                    .await;
                let still = this.update(cx, |s, cx| {
                    let connecting = s.link == Link::Connecting;
                    if connecting {
                        cx.emit(SessionEvent::Waiting);
                    }
                    connecting
                });
                if !matches!(still, Ok(true)) {
                    return;
                }
            }
        })
        .detach();
        let mut session = Self::new(client, Link::Connecting, notifier, cx);
        session.hold();
        session
    }

    fn hold(&mut self) -> bool {
        if self.link != Link::Connecting || !self.client.is_ready() {
            return false;
        }
        self.link = Link::Up;
        self.learn_file_names();
        self.select_first();
        self.update_open();
        true
    }

    fn held(&mut self, cx: &mut Context<Self>) {
        cx.emit(SessionEvent::Changed(Change::Reset));
        cx.emit(SessionEvent::Selected);
        cx.emit(SessionEvent::Open);
    }

    pub fn waiting_for(&self) -> Option<x100_client::words::Connecting> {
        if self.link != Link::Connecting || self.made.elapsed() < SAY_WHY_AFTER {
            return None;
        }
        Some(x100_client::words::Connecting {
            awaiting: self.client.awaiting(),
            last_error: self.client.last_error(),
        })
    }

    fn new(client: Client, link: Link, notifier: Notifier, cx: &mut Context<Self>) -> Self {
        let mut changes = client.changes();
        let pump = cx.spawn(async move |this, cx| {
            loop {
                let change = match changes.recv().await {
                    Ok(change) => change,
                    Err(RecvError::Lagged(_)) => Change::Reset,
                    Err(RecvError::Closed) => return,
                };
                if this.update(cx, |s, cx| s.apply(change, cx)).is_err() {
                    return;
                }
            }
        });
        let (found, asks) = crate::found::Found::new();
        let finder = cx.spawn({
            let client = client.clone();
            async move |this, cx| {
                crate::found::answer(client, asks, |project, learn| {
                    this.update(cx, |s, cx| {
                        if learn(&mut s.found.borrow_mut()) {
                            cx.emit(SessionEvent::FilesMoved(Moved::In(project)));
                        }
                    })
                    .is_ok()
                })
                .await
            }
        });
        Self {
            client,
            selected: None,
            choosing_project: true,
            link,
            previews: HashMap::new(),
            file_names: HashMap::new(),
            open: waiting::Open::default(),
            acknowledgements: Acknowledgements::load(cx),
            revealing: None,
            settings_open: false,
            active: true,
            notifier,
            sent: Vec::new(),
            made: std::time::Instant::now(),
            found: std::cell::RefCell::new(found),
            lightbox: None,
            pictures: HashMap::new(),
            _pump: pump,
            _finder: finder,
        }
    }

    pub fn client(&self) -> &Client {
        &self.client
    }

    pub fn link(&self) -> &Link {
        &self.link
    }

    pub fn connection_notice(&self) -> Option<String> {
        match self.link {
            Link::Connecting | Link::Failed(_) => None,
            Link::Up | Link::Down => self
                .client
                .stale()
                .map(|s| s.says(x100_client::link::RESTART_APP)),
        }
    }

    pub fn selected(&self) -> Option<ProjectId> {
        self.selected
    }

    pub fn file_names(&self) -> &HashMap<FileId, String> {
        &self.file_names
    }

    pub fn select(&mut self, project: ProjectId, cx: &mut Context<Self>) {
        self.revealing = None;
        if self.choosing_project || self.selected != Some(project) || self.settings_open {
            self.choosing_project = false;
            self.selected = Some(project);
            self.settings_open = false;
            cx.emit(SessionEvent::Selected);
        }
    }

    pub fn reveal(&mut self, project: ProjectId, cx: &mut Context<Self>) {
        self.select(project, cx);
        if self.attention_cards(project).is_empty() {
            self.reveal_dock(project, cx);
        } else {
            self.revealing = Some(project);
            cx.emit(SessionEvent::Reveal(project));
        }
    }

    pub(crate) fn attention_cards(&self, project: ProjectId) -> Vec<Waiting> {
        self.project(project, |p, d| {
            waiting::open(p, d)
                .into_iter()
                .filter(|w| {
                    x100_core::need::is_card(&w.kind)
                        && self.acknowledgements.needs_attention(project, &w.kind)
                })
                .collect()
        })
        .unwrap_or_default()
    }

    fn reveal_dock(&self, project: ProjectId, cx: &mut Context<Self>) {
        if let Some(key) = self
            .project(project, |p, d| {
                x100_client::stack::items(p, d).first().map(|i| i.key)
            })
            .flatten()
        {
            cx.emit(SessionEvent::Stack(project, key));
        }
    }

    pub fn revealing(&self) -> Option<ProjectId> {
        self.revealing
    }

    pub fn revealed(&mut self) {
        self.revealing = None;
    }

    pub fn start_new(&mut self, cx: &mut Context<Self>) {
        self.choosing_project = true;
        cx.emit(SessionEvent::Selected);
    }

    pub(crate) fn close_project_picker(&mut self, cx: &mut Context<Self>) {
        self.choosing_project = false;
        cx.emit(SessionEvent::Selected);
    }

    pub fn project<R>(
        &self,
        project: ProjectId,
        f: impl FnOnce(&ProjectState, &DaemonState) -> R,
    ) -> Option<R> {
        self.client
            .with_state(|s| s.projects.get(&project).map(|p| f(p, &s.daemon)))
    }

    fn apply(&mut self, change: Change, cx: &mut Context<Self>) {
        if change == Change::Reset {
            self.open.invalidate();
        }
        let first_snapshot = change == Change::Reset && self.hold();
        if let Some(link) = self.link.after(&change) {
            self.link = link;
        }
        let files_changed = match &change {
            Change::Reset => true,
            Change::Project { changes, .. } => changes.parts.contains(&ProjectPart::Files),
            _ => false,
        };
        if files_changed {
            self.learn_file_names();
        }
        let moved = Moved::by(&change);
        self.found.get_mut().look_again(moved);
        let mut selection_changed = false;
        if first_snapshot {
            selection_changed = self.selected.is_some();
        } else if matches!(change, Change::Daemon(_) | Change::Reset)
            && let Some(selected) = self.selected
        {
            let still_exists = self
                .client
                .with_state(|s| s.daemon.project(selected).is_some());
            if !still_exists {
                self.select_first();
                selection_changed = true;
            }
        }
        cx.emit(SessionEvent::Changed(change));
        if moved != Moved::Nowhere {
            cx.emit(SessionEvent::FilesMoved(moved));
        }
        if selection_changed {
            cx.emit(SessionEvent::Selected);
        }
        if self.update_open() {
            cx.emit(SessionEvent::Open);
        }
        if let Some(project) = self.revealing
            && self.attention_cards(project).is_empty()
        {
            self.revealing = None;
            self.reveal_dock(project, cx);
        }
    }

    pub(crate) fn update_open(&mut self) -> bool {
        if self.link == Link::Connecting {
            return false;
        }
        let open = &mut self.open;
        let acknowledgements = &self.acknowledgements;
        let (notices, changed) = self.client.with_state(|s| {
            let (added, changed) = open.update_visible(&s.projects, &s.daemon, |project, kind| {
                acknowledgements.needs_attention(project, kind)
            });
            let notices = added
                .into_iter()
                .filter(|(project, _)| {
                    s.daemon.settings().desktop_notifications
                        && !(self.active && self.selected == Some(*project))
                })
                .map(|(project, w)| waiting::notification(&s.projects[&project], &s.daemon, &w))
                .collect::<Vec<_>>();
            (notices, changed)
        });
        for (title, body) in notices {
            (self.notifier)(title.clone(), body.clone());
            self.sent.push((title, body));
        }
        changed
    }

    pub fn open_count(&self, project: ProjectId) -> usize {
        self.open.count(project)
    }

    pub fn show_in_stack(
        &mut self,
        project: ProjectId,
        key: x100_core::fold::Key,
        cx: &mut Context<Self>,
    ) {
        cx.emit(SessionEvent::Stack(project, key));
    }

    pub fn settings_open(&self) -> bool {
        self.settings_open
    }

    pub fn sent(&self) -> &[(String, String)] {
        &self.sent
    }

    pub fn open_settings(&mut self, cx: &mut Context<Self>) {
        if !self.settings_open {
            self.settings_open = true;
            cx.emit(SessionEvent::Selected);
        }
    }

    pub fn close_settings(&mut self, cx: &mut Context<Self>) {
        if self.settings_open {
            self.settings_open = false;
            cx.emit(SessionEvent::Selected);
        }
    }

    pub fn set_active(&mut self, active: bool) {
        self.active = active;
    }

    fn learn_file_names(&mut self) {
        let names = &mut self.file_names;
        self.client.with_state(|s| {
            for p in s.projects.values() {
                names.extend(p.files().map(|f| (f.file.id, f.file.name.clone())));
            }
        });
    }

    fn select_first(&mut self) {
        self.selected = self.client.with_state(|s| {
            s.daemon
                .projects()
                .find(|(_, e)| !e.archived)
                .or_else(|| s.daemon.projects().next())
                .map(|(id, _)| id)
        });
        self.choosing_project = self.selected.is_none();
    }

    pub fn image(
        &mut self,
        project: ProjectId,
        file: FileId,
        media_type: &str,
        cx: &mut Context<Self>,
    ) -> Option<Arc<Image>> {
        let format = image_format(media_type)?;
        match self.previews.get(&file) {
            Some(Preview::Ready { image, .. }) => return Some(image.clone()),
            Some(Preview::Loading | Preview::Failed) => return None,
            None => {}
        }
        self.previews.insert(file, Preview::Loading);
        let client = self.client.clone();
        let media = media_type.to_owned();
        cx.spawn(async move |this, cx| {
            let preview = match client.read_file(project, file).await {
                Ok((_, bytes)) => {
                    cx.background_executor()
                        .spawn(async move { build_preview(format, &media, bytes) })
                        .await
                }
                Err(e) => {
                    log::warn!("could not read {file} for a preview: {e}");
                    Preview::Failed
                }
            };
            let _ = this.update(cx, |s, cx| {
                s.previews.insert(file, preview);
                cx.emit(SessionEvent::Preview);
            });
        })
        .detach();
        None
    }

    pub fn file_ref(
        &self,
        project: ProjectId,
        from: x100_proto::FileFrom,
        link: &x100_client::file_links::FileLink,
    ) -> Option<crate::markdown::Ref> {
        self.found
            .borrow_mut()
            .link(project, from, link, false)
            .map(crate::markdown::Ref::Path)
    }

    pub(crate) fn read_file_target(
        &self,
        project: ProjectId,
        from: x100_proto::FileFrom,
        path: &str,
    ) -> Option<crate::found::FileTarget> {
        let mut found = self.found.borrow_mut();
        let id = found.link(
            project,
            from,
            &x100_client::file_links::FileLink {
                path: path.into(),
                line: None,
                col: None,
                heading: None,
            },
            true,
        )?;
        found.target(id).cloned()
    }

    pub fn upload_ref(&self, project: ProjectId, file: FileId) -> crate::markdown::Ref {
        self.target_ref(crate::found::FileTarget::Upload { project, file })
    }

    pub fn target_ref(&self, target: crate::found::FileTarget) -> crate::markdown::Ref {
        crate::markdown::Ref::Path(self.found.borrow_mut().intern(target))
    }

    pub fn picture(
        &mut self,
        target: &crate::found::FileTarget,
        cx: &mut Context<Self>,
    ) -> Option<crate::viewer::picture::Picture> {
        match self.pictures.get(target) {
            Some(Some(Ok(picture))) => return Some(picture.clone()),
            Some(_) => return None,
            None => {}
        }
        self.pictures.insert(target.clone(), None);
        let (client, target) = (self.client.clone(), target.clone());
        cx.spawn(async move |this, cx| {
            let loaded = crate::viewer::picture::load(
                client,
                target.clone(),
                cx.background_executor().clone(),
            )
            .await;
            let _ = this.update(cx, |s, cx| {
                s.pictures.insert(target, Some(loaded));
                cx.emit(SessionEvent::Preview);
            });
        })
        .detach();
        None
    }

    pub fn lightbox(&self) -> Option<Entity<crate::lightbox::Lightbox>> {
        self.lightbox.clone()
    }

    pub fn set_lightbox(
        &mut self,
        lightbox: Option<Entity<crate::lightbox::Lightbox>>,
        cx: &mut Context<Self>,
    ) {
        self.lightbox = lightbox;
        cx.emit(SessionEvent::Lightbox);
    }

    pub fn file_target(&self, id: u32) -> Option<crate::found::FileTarget> {
        self.found.borrow().target(id).cloned()
    }

    pub fn still(&self, file: FileId) -> Option<Arc<RenderImage>> {
        match self.previews.get(&file) {
            Some(Preview::Ready { still, .. }) => still.clone(),
            _ => None,
        }
    }

    pub fn preview_picture(
        &self,
        file: FileId,
        name: String,
    ) -> Option<crate::viewer::picture::Picture> {
        match self.previews.get(&file) {
            Some(Preview::Ready {
                picture: Some(picture),
                ..
            }) => {
                let mut out = picture.clone();
                out.name = name;
                Some(out)
            }
            _ => None,
        }
    }

    pub fn keep_image(&mut self, file: FileId, media_type: &str, bytes: &[u8]) {
        if let Some(format) = image_format(media_type) {
            self.previews
                .insert(file, build_preview(format, media_type, bytes.to_vec()));
        }
    }
}

fn build_preview(format: ImageFormat, media_type: &str, bytes: Vec<u8>) -> Preview {
    let still = (format == ImageFormat::Gif)
        .then(|| first_frame(&bytes))
        .flatten()
        .map(Arc::new);
    let image = Arc::new(Image::from_bytes(format, bytes.clone()));
    let picture = if format == ImageFormat::Gif {
        crate::viewer::picture::gif("", &bytes, Some(image.clone())).ok()
    } else {
        crate::viewer::picture::decode("", media_type, &bytes).ok()
    };
    Preview::Ready {
        image,
        still,
        picture,
    }
}

pub fn first_frame(bytes: &[u8]) -> Option<RenderImage> {
    use image::AnimationDecoder;
    let decoder = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(bytes)).ok()?;
    let mut pixels = decoder.into_frames().next()?.ok()?.into_buffer();
    for p in pixels.pixels_mut() {
        p.0.swap(0, 2);
    }
    Some(RenderImage::new([image::Frame::new(pixels)]))
}

pub fn image_format(media_type: &str) -> Option<ImageFormat> {
    Some(match media_type {
        "image/png" => ImageFormat::Png,
        "image/jpeg" => ImageFormat::Jpeg,
        "image/gif" => ImageFormat::Gif,
        "image/webp" => ImageFormat::Webp,
        "image/svg+xml" => ImageFormat::Svg,
        "image/bmp" => ImageFormat::Bmp,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_never_up_stays_connecting_when_the_daemon_closes_before_it_answers() {
        let lost = Change::Connection { connected: false };
        assert_eq!(Link::Connecting.after(&lost), None);
        assert_eq!(Link::Up.after(&lost), Some(Link::Down));
        assert_eq!(Link::Failed("old".into()).after(&lost), None);
        assert_eq!(Link::Connecting.after(&Change::Reset), Some(Link::Up));
        assert_eq!(
            Link::Down.after(&Change::Connection { connected: true }),
            Some(Link::Up)
        );
    }
}
