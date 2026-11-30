//! The app's one connection to the daemon, as a GPUI entity. It holds the client, which project
//! is selected, and images fetched for previews, and turns the client's changes into events
//! each view subscribes to. Everything else is read from the client's folded state when drawn.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{Context, EventEmitter, Image, ImageFormat, RenderImage, SharedString, Task};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::oneshot;
use x100_client::viewer::{self, Viewing};
use x100_client::waiting::{self, Across, Item, Watch};
use x100_client::{Change, Client, ClientError};
use x100_core::fold::{DaemonState, ProjectPart, ProjectState};
use x100_core::id::{FileId, ProjectId};

pub enum SessionEvent {
    /// Something in the daemon's state changed, in the client's terms.
    Changed(Change),
    /// Another project was selected, or a new one is being started.
    Selected,
    /// An image for a preview has arrived.
    Preview,
    /// What waits for the builder changed, or the list was opened or closed.
    Needs,
    /// The window is still connecting, and what it says it waits for may have moved on.
    Waiting,
    /// The evidence viewer opened, moved along its list, or closed.
    Viewer,
}

/// How long the window says only "Connecting to the daemon…" before it says what it waits for.
pub const SAY_WHY_AFTER: std::time::Duration = std::time::Duration::from_secs(3);

/// How a notification reaches the desktop: the system's own, or a stand-in in tests.
pub type Notifier = Arc<dyn Fn(String, String) + Send + Sync>;

/// Set to `off` in the app's environment, it sends no desktop notification at all. Every script
/// that starts the app for a capture sets it, through `screenshots/lib.sh`, so a capture never
/// reaches the session bus it inherits, which may be the builder's own desktop.
pub const NOTIFICATIONS_ENV: &str = "X100_DESKTOP_NOTIFICATIONS";

/// Whether the environment's value for [`NOTIFICATIONS_ENV`] lets the app notify.
pub fn notifications_allowed(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_none_or(|v| v != "off")
}

/// The system's notification, sent off the window's thread: the call is a D-Bus round trip on
/// Linux, which may be slow or fail where no notification service runs, as under WSLg. Nothing
/// at all with [`NOTIFICATIONS_ENV`] off.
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
        /// A GIF's first frame, decoded alone, to show while GPUI decodes every frame.
        still: Option<Arc<RenderImage>>,
    },
    Failed,
}

/// Where the connection to the daemon stands, as the window shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// The window opened before the daemon answered, and its state is not held yet.
    Connecting,
    Up,
    /// The connection was lost; the client connects again by itself.
    Down,
    /// The first connection failed and the client has stopped trying: why, as a sentence.
    Failed(SharedString),
}

/// A place across every project, shown in the main area instead of the selected project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Aside {
    /// What waits for the builder.
    Needs,
}

pub struct Session {
    client: Client,
    /// `None` while the builder is starting a new project: the window shows the CEO and the box
    /// for the first message, and the project is created when that is sent.
    selected: Option<ProjectId>,
    link: Link,
    previews: HashMap<FileId, Preview>,
    /// Every file's name as long as the window has been open, so the Log can say which file was
    /// removed after the state has forgotten it.
    file_names: HashMap<FileId, String>,
    /// What waits for the builder across every project, and which of it is new.
    across: Across,
    watch: Watch,
    needs: Vec<Item>,
    /// Items added since the builder last opened the list: the mark on the sidebar's row.
    unseen: usize,
    aside: Option<Aside>,
    /// The evidence viewer's list and the item on show, while it is open over the window.
    viewing: Option<Viewing>,
    /// The ffmpeg tools on this machine, which play a video in the viewer. `None` without them.
    video_tool: Option<crate::video::Tool>,
    /// Whether the system settings modal is open over the window.
    settings_open: bool,
    /// The window has the desktop's focus.
    active: bool,
    notifier: Notifier,
    /// Every notification sent, as title and body, oldest first.
    sent: Vec<(String, String)>,
    /// When the session was made, for how long it has been connecting.
    made: std::time::Instant,
    _pump: Task<()>,
}

impl EventEmitter<SessionEvent> for Session {}

impl Session {
    pub fn with_notifier(client: Client, notifier: Notifier, cx: &mut Context<Self>) -> Self {
        let mut session = Self::new(client, Link::Connecting, notifier, cx);
        session.hold();
        session
    }

    /// A session on a client that may still be connecting. The window shows it at once; its
    /// projects fill in when the first snapshot arrives, from whichever says so first: the
    /// client's `Reset`, `ready`, or, for a session made after both had gone by, the client
    /// already holding it. If the connection fails for good, `failed` is set and the window says
    /// why.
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
        // While it connects, the window looks again now and then, so it can say what it waits
        // for once that has taken a while.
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
        // Read after `new` subscribed, so a snapshot is either held now or announced to the pump.
        session.hold();
        session
    }

    /// Takes the client's state as the window's first, if the client holds one and the window
    /// has not taken it yet: the link is up, the window learns the files' names, opens on the
    /// first project and works out what waits for the builder. Says whether it did; doing it
    /// again does nothing, whichever of `Reset`, `ready` and a late session comes second.
    fn hold(&mut self) -> bool {
        if self.link != Link::Connecting || !self.client.is_ready() {
            return false;
        }
        self.link = Link::Up;
        self.learn_file_names();
        self.select_first();
        self.update_needs();
        true
    }

    /// Tells the views that the window took the client's state.
    fn held(&mut self, cx: &mut Context<Self>) {
        cx.emit(SessionEvent::Changed(Change::Reset));
        cx.emit(SessionEvent::Selected);
        cx.emit(SessionEvent::Needs);
    }

    /// While the window is connecting and has been for a while, what it waits for.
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
        // Subscribed before anything is read, so no change falls between a read and the pump.
        let mut changes = client.changes();
        let pump = cx.spawn(async move |this, cx| {
            loop {
                let change = match changes.recv().await {
                    Ok(change) => change,
                    // Too far behind to know what changed: everything may have.
                    Err(RecvError::Lagged(_)) => Change::Reset,
                    Err(RecvError::Closed) => return,
                };
                if this.update(cx, |s, cx| s.apply(change, cx)).is_err() {
                    return;
                }
            }
        });
        Self {
            client,
            selected: None,
            link,
            previews: HashMap::new(),
            file_names: HashMap::new(),
            across: Across::default(),
            watch: Watch::default(),
            needs: Vec::new(),
            unseen: 0,
            aside: None,
            viewing: None,
            video_tool: crate::video::installed(),
            settings_open: false,
            active: true,
            notifier,
            sent: Vec::new(),
            made: std::time::Instant::now(),
            _pump: pump,
        }
    }

    pub fn client(&self) -> &Client {
        &self.client
    }

    pub fn link(&self) -> &Link {
        &self.link
    }

    /// What the window says above everything while the state it holds is not the daemon's now:
    /// the connection is lost, or the daemon is another build. The client says when, as it does
    /// for the terminal and the MCP server, and the words are theirs too.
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

    /// The names of the files seen so far, removed ones included.
    pub fn file_names(&self) -> &HashMap<FileId, String> {
        &self.file_names
    }

    pub fn select(&mut self, project: ProjectId, cx: &mut Context<Self>) {
        if self.selected != Some(project) || self.aside.is_some() || self.settings_open {
            self.selected = Some(project);
            self.aside = None;
            self.settings_open = false;
            cx.emit(SessionEvent::Selected);
        }
    }

    /// Shows the start of a new project, which exists only once its first message is sent.
    pub fn start_new(&mut self, cx: &mut Context<Self>) {
        let was_open = self.aside.take().is_some() || std::mem::take(&mut self.settings_open);
        if self.selected.take().is_some() || was_open {
            cx.emit(SessionEvent::Selected);
        }
    }

    /// Reads one project's state, with the daemon's for the names of harnesses and machines.
    pub fn project<R>(
        &self,
        project: ProjectId,
        f: impl FnOnce(&ProjectState, &DaemonState) -> R,
    ) -> Option<R> {
        self.client
            .with_state(|s| s.projects.get(&project).map(|p| f(p, &s.daemon)))
    }

    fn apply(&mut self, change: Change, cx: &mut Context<Self>) {
        // The first snapshot of a window that opened before the daemon answered: it opens on the
        // first project then, as one opened on a connected client does at once.
        let first_snapshot = change == Change::Reset && self.hold();
        match (&change, &self.link) {
            (_, Link::Failed(_)) => {}
            (Change::Reset, _) => self.link = Link::Up,
            // Connected is not yet held: until the first snapshot, the window is connecting.
            (Change::Connection { connected: true }, Link::Connecting) => {}
            (Change::Connection { connected }, _) => {
                self.link = if *connected { Link::Up } else { Link::Down };
            }
            _ => {}
        }
        let files_changed = match &change {
            Change::Reset => true,
            Change::Project { changes, .. } => changes.parts.contains(&ProjectPart::Files),
            _ => false,
        };
        if files_changed {
            self.learn_file_names();
        }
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
        if selection_changed {
            cx.emit(SessionEvent::Selected);
        }
        if self.update_needs() {
            cx.emit(SessionEvent::Needs);
        }
    }

    /// Works the list out again, notifies the desktop of each item added, and says whether the
    /// list changed. No item already waiting when the window opened is new; nor is one in the
    /// project the builder is looking at, in a window that has the focus; and nothing is sent
    /// with notifications turned off.
    fn update_needs(&mut self) -> bool {
        // Nothing is held yet, so the first look comes with the first snapshot and finds
        // nothing new in it.
        if self.link == Link::Connecting {
            return false;
        }
        let items = self
            .client
            .with_state(|s| self.across.update(&s.projects, &s.daemon));
        let added: Vec<Item> = self.watch.added(&items).into_iter().cloned().collect();
        let on = self
            .client
            .with_state(|s| s.daemon.settings().desktop_notifications);
        for item in &added {
            let looking = self.active
                && item.project.is_some()
                && self.selected == item.project
                && self.aside.is_none();
            if looking {
                continue;
            }
            if self.aside != Some(Aside::Needs) {
                self.unseen += 1;
            }
            if on {
                let (title, body) = self.client.with_state(|s| {
                    let p = item.project.and_then(|p| s.projects.get(&p));
                    waiting::notification(p, &s.daemon, item)
                });
                (self.notifier)(title.clone(), body.clone());
                self.sent.push((title, body));
            }
        }
        let changed = items != self.needs;
        self.needs = items;
        changed
    }

    /// What waits for the builder across every project, oldest first.
    pub fn needs(&self) -> &[Item] {
        &self.needs
    }

    /// How many items came since the list was last open.
    pub fn unseen(&self) -> usize {
        self.unseen
    }

    /// The place across every project shown instead of the selected project, if one is.
    pub fn aside(&self) -> Option<Aside> {
        self.aside
    }

    pub fn needs_open(&self) -> bool {
        self.aside == Some(Aside::Needs)
    }

    pub fn settings_open(&self) -> bool {
        self.settings_open
    }

    /// The notifications sent so far, as title and body.
    pub fn sent(&self) -> &[(String, String)] {
        &self.sent
    }

    /// The evidence viewer's list and the item on show, while it is open.
    /// The ffmpeg tools that play a video here, if the machine has them.
    pub fn video_tool(&self) -> Option<&crate::video::Tool> {
        self.video_tool.as_ref()
    }

    /// Sets the video tools, so a test can show a machine without them.
    pub fn set_video_tool(&mut self, tool: Option<crate::video::Tool>) {
        self.video_tool = tool;
    }

    pub fn viewing(&self) -> Option<&Viewing> {
        self.viewing.as_ref()
    }

    /// Opens the evidence viewer on `file` in `items`, the files of one thread. Nothing opens for
    /// a file the list does not hold.
    pub fn open_viewer(&mut self, items: Vec<viewer::Item>, file: FileId, cx: &mut Context<Self>) {
        if let Some(v) = Viewing::open(items, file) {
            self.viewing = Some(v);
            cx.emit(SessionEvent::Viewer);
        }
    }

    /// Moves the viewer along its list. It stays on the item at either end.
    pub fn step_viewer(&mut self, by: isize, cx: &mut Context<Self>) {
        if self.viewing.as_mut().is_some_and(|v| v.step(by)) {
            cx.emit(SessionEvent::Viewer);
        }
    }

    pub fn close_viewer(&mut self, cx: &mut Context<Self>) {
        if self.viewing.take().is_some() {
            cx.emit(SessionEvent::Viewer);
        }
    }

    pub fn open_needs(&mut self, cx: &mut Context<Self>) {
        self.aside = Some(Aside::Needs);
        self.settings_open = false;
        self.unseen = 0;
        cx.emit(SessionEvent::Needs);
    }

    /// Opens the system settings modal over the window.
    pub fn open_settings(&mut self, cx: &mut Context<Self>) {
        if !self.settings_open {
            self.settings_open = true;
            cx.emit(SessionEvent::Selected);
        }
    }

    /// Closes the system settings modal.
    pub fn close_settings(&mut self, cx: &mut Context<Self>) {
        if self.settings_open {
            self.settings_open = false;
            cx.emit(SessionEvent::Selected);
        }
    }

    /// Whether the window has the desktop's focus, as the shell sees it when it draws.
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

    /// Opens on the first project, if there is one. With none, the window starts a new one.
    /// Only when the window opens: later, no selection means a new project is being started.
    fn select_first(&mut self) {
        self.selected = self.client.with_state(|s| {
            s.daemon
                .projects()
                .find(|(_, e)| !e.archived)
                .or_else(|| s.daemon.projects().next())
                .map(|(id, _)| id)
        });
    }

    /// The image to preview a file with, fetched from the daemon the first time it is asked for.
    /// `None` while it loads, and for anything that is not an image.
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
        cx.spawn(async move |this, cx| {
            let preview = match client.read_file(project, file).await {
                Ok((_, bytes)) => {
                    let (still, bytes) = cx
                        .background_executor()
                        .spawn(async move {
                            let still = (format == ImageFormat::Gif)
                                .then(|| first_frame(&bytes))
                                .flatten()
                                .map(Arc::new);
                            (still, bytes)
                        })
                        .await;
                    Preview::Ready {
                        image: Arc::new(Image::from_bytes(format, bytes)),
                        still,
                    }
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

    /// A recording's first frame, once its file has been read: drawn under the GIF, so the card
    /// shows the recording at once while GPUI decodes every frame. `None` for anything else.
    pub fn still(&self, file: FileId) -> Option<Arc<RenderImage>> {
        match self.previews.get(&file) {
            Some(Preview::Ready { still, .. }) => still.clone(),
            _ => None,
        }
    }

    /// Whether the file's bytes could not be read, so no preview will come.
    pub fn preview_failed(&self, file: FileId) -> bool {
        matches!(self.previews.get(&file), Some(Preview::Failed))
    }

    /// Keeps the bytes of a file just uploaded, so its preview needs no second read.
    pub fn keep_image(&mut self, file: FileId, media_type: &str, bytes: &[u8]) {
        if let Some(format) = image_format(media_type) {
            let still = (format == ImageFormat::Gif)
                .then(|| first_frame(bytes))
                .flatten()
                .map(Arc::new);
            let image = Arc::new(Image::from_bytes(format, bytes.to_vec()));
            self.previews.insert(file, Preview::Ready { image, still });
        }
    }
}

/// The first frame of a GIF, decoded alone: one frame, where GPUI's own decoding of the file
/// takes every frame before it shows any. `None` for bytes that are not a GIF.
pub fn first_frame(bytes: &[u8]) -> Option<RenderImage> {
    use image::AnimationDecoder;
    let decoder = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(bytes)).ok()?;
    let mut pixels = decoder.into_frames().next()?.ok()?.into_buffer();
    // GPUI draws BGRA.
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
