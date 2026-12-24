use std::collections::HashMap;
use std::sync::Arc;

use gpui::{Context, Entity, EventEmitter, Image, ImageFormat, RenderImage, SharedString, Task};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::oneshot;
use x100_client::found_files::Moved;
use x100_client::waiting;
use x100_client::{Change, Client, ClientError};
use x100_core::fold::{DaemonState, Key, ProjectPart, ProjectState, Waiting};
use x100_core::id::{FileId, MessageId, ProjectId};
use x100_core::message::ChatTarget;

use crate::acknowledgement::Acknowledgements;
use crate::found::FileTarget;
use crate::viewer::picture::{self, Picture, Resolution};

pub enum SessionEvent {
    Changed(Change),
    Selected,
    ConversationBegun,
    Preview,
    Open,
    FocusLead(ProjectId),
    Waiting,
    Stack(ProjectId, Key),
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
        picture: Option<Box<Picture>>,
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

const THUMBNAILS: usize = 64;
const PARALLEL_LOADS: usize = 2;

#[derive(Default)]
struct Pictures {
    entries: Vec<Thumbnail>,
    scheduled: bool,
}

struct Thumbnail {
    target: FileTarget,
    reads: HashMap<String, usize>,
    visible: bool,
    priority: bool,
    loading: bool,
    pending: bool,
    failed: bool,
    picture: Option<Picture>,
}

impl Pictures {
    fn request(&mut self, target: &FileTarget, read: Option<(&str, usize)>) -> Option<Picture> {
        let entry = match self.entries.iter().position(|e| &e.target == target) {
            Some(i) => &mut self.entries[i],
            None if self.entries.len() >= 2 * THUMBNAILS => return None,
            None => {
                self.entries.push(Thumbnail {
                    target: target.clone(),
                    reads: HashMap::new(),
                    visible: false,
                    priority: false,
                    loading: false,
                    pending: true,
                    failed: false,
                    picture: None,
                });
                self.entries.last_mut().unwrap()
            }
        };
        entry.visible = true;
        if let Some((row, count)) = read {
            let previous = entry.reads.entry(row.to_owned()).or_default();
            if count > *previous {
                *previous = count;
                entry.pending = true;
            }
        }
        entry.picture.clone()
    }

    fn plan(&mut self, mut release: impl FnMut(Picture)) -> Vec<FileTarget> {
        self.scheduled = false;
        self.entries
            .sort_by_key(|e| (!e.loading, !e.priority, !e.visible));
        for entry in self.entries.drain(self.entries.len().min(THUMBNAILS)..) {
            if let Some(picture) = entry.picture {
                release(picture);
            }
        }
        let mut slots = PARALLEL_LOADS - self.entries.iter().filter(|e| e.loading).count();
        let mut targets = Vec::new();
        for entry in &mut self.entries {
            if (std::mem::take(&mut entry.visible) || entry.priority)
                && entry.pending
                && !entry.loading
                && slots > 0
            {
                slots -= 1;
                entry.loading = true;
                entry.pending = false;
                targets.push(entry.target.clone());
            }
        }
        targets
    }

    fn finish(
        &mut self,
        target: &FileTarget,
        loaded: Option<Picture>,
    ) -> Option<(Picture, Option<Picture>)> {
        let entry = self.entries.iter_mut().find(|e| &e.target == target)?;
        entry.loading = false;
        if entry.pending {
            return None;
        }
        entry.priority = false;
        entry.failed = loaded.is_none();
        let thumbnail = loaded?;
        let old = entry.picture.replace(thumbnail.clone());
        Some((thumbnail, old))
    }
}

pub struct Session {
    client: Client,
    selected: Option<ProjectId>,
    conversations: HashMap<ProjectId, ChatTarget>,
    pub(crate) native: HashMap<ProjectId, Vec<x100_core::thread::ThreadInfo>>,
    pub(crate) jump: Option<(ProjectId, ChatTarget, String)>,
    pub(crate) call_jump: Option<(x100_core::thread::ThreadKey, String, std::time::Instant)>,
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
    pictures: Pictures,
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
        self.reconcile_conversations(None);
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
            conversations: HashMap::new(),
            native: HashMap::new(),
            jump: None,
            call_jump: None,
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
            pictures: Pictures::default(),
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

    pub fn conversation(&self, project: ProjectId) -> ChatTarget {
        self.conversations
            .get(&project)
            .copied()
            .unwrap_or_default()
    }

    pub(crate) fn jump_to(
        &mut self,
        project: ProjectId,
        target: ChatTarget,
        key: String,
        cx: &mut Context<Self>,
    ) {
        if self.select_conversation(project, target, cx) {
            self.jump = Some((project, target, key));
            cx.emit(SessionEvent::FocusLead(project));
        }
    }

    pub(crate) fn thread_title(&self, project: ProjectId) -> String {
        let target = self.conversation(project);
        self.project(project, |p, _| {
            p.conversations()
                .into_iter()
                .find(|c| c.target == target)
                .map(|c| c.title)
        })
        .flatten()
        .unwrap_or_else(|| "New thread".into())
    }

    pub fn select(&mut self, project: ProjectId, cx: &mut Context<Self>) {
        self.turn_to(project, self.conversation(project), cx);
    }

    pub fn select_conversation(
        &mut self,
        project: ProjectId,
        target: ChatTarget,
        cx: &mut Context<Self>,
    ) -> bool {
        let offered = self
            .project(project, |p, _| {
                let begun = p.conversations();
                match target {
                    ChatTarget::New => p.conversation_root(ChatTarget::Primary).is_some(),
                    ChatTarget::Primary | ChatTarget::Thread(_) => {
                        begun.iter().any(|c| c.target == target)
                    }
                }
            })
            .unwrap_or(false);
        if offered {
            self.turn_to(project, target, cx);
        }
        offered
    }

    pub(crate) fn conversation_begun(
        &mut self,
        project: ProjectId,
        first: MessageId,
        cx: &mut Context<Self>,
    ) {
        if self.conversation(project) == ChatTarget::New {
            self.conversations
                .insert(project, ChatTarget::Thread(first));
            cx.emit(SessionEvent::ConversationBegun);
        }
    }

    pub(crate) fn turn_to(
        &mut self,
        project: ProjectId,
        target: ChatTarget,
        cx: &mut Context<Self>,
    ) {
        self.revealing = None;
        self.jump = None;
        let moved = self.conversation(project) != target;
        self.conversations.insert(project, target);
        if moved || self.choosing_project || self.selected != Some(project) || self.settings_open {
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

    fn reveal_dock(&mut self, project: ProjectId, cx: &mut Context<Self>) {
        if let Some(key) = self
            .project(project, |p, d| {
                x100_client::stack::items(p, d).first().map(|i| i.key)
            })
            .flatten()
        {
            self.show_in_stack(project, key, cx);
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
        if moved == Moved::Anywhere {
            for entry in &mut self.pictures.entries {
                entry.pending |= entry.failed && !entry.loading;
            }
        }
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
        let previous = self.selected.map(|id| self.conversation(id));
        match &change {
            Change::Reset if !first_snapshot => self.reconcile_conversations(None),
            Change::Project {
                project, changes, ..
            } if changes.parts.contains(&ProjectPart::Chat) => {
                self.reconcile_conversations(Some(*project))
            }
            _ => {}
        }
        selection_changed |= previous != self.selected.map(|id| self.conversation(id));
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

    pub fn show_in_stack(&mut self, project: ProjectId, key: Key, cx: &mut Context<Self>) {
        if let Key::Question(question) = key
            && let Some(asked_in) = self.project(project, |p, _| p.message_target(question))
        {
            self.turn_to(project, asked_in, cx);
        }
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

    fn reconcile_conversations(&mut self, changed: Option<ProjectId>) {
        let choices = &mut self.conversations;
        self.client.with_state(|s| {
            for (&id, p) in &s.projects {
                if changed.is_some_and(|c| c != id) {
                    continue;
                }
                let current = choices.get(&id).copied().unwrap_or_default();
                if p.removed_conversation(current) {
                    let next = p
                        .conversations()
                        .first()
                        .map_or(ChatTarget::New, |c| c.target);
                    choices.insert(id, next);
                }
            }
        });
    }

    pub(crate) fn select_arrived(&mut self, cx: &mut Context<Self>) {
        if self.link == Link::Connecting || self.selected.is_some() {
            return;
        }
        let choosing = self.choosing_project;
        self.select_first();
        if self.selected.is_some() {
            cx.emit(SessionEvent::Selected);
        } else {
            self.choosing_project = choosing;
        }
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
        let mut found = self.found.borrow_mut();
        if x100_client::file_links::names_commit(link)
            && let Some(commit) = found.commit_named(project, &link.path)
        {
            return Some(crate::markdown::Ref::Commit(commit));
        }
        found
            .link(project, from, link, false)
            .map(crate::markdown::Ref::Path)
    }

    pub fn skill_ref(&self, name: &str) -> crate::markdown::Ref {
        crate::markdown::Ref::Skill(self.found.borrow_mut().skill_named(name))
    }

    pub fn shelf_holds(&self, project: ProjectId, name: &str) -> bool {
        self.found.borrow_mut().shelf_holds(project, name)
    }

    pub fn skill_target(&self, id: u32) -> Option<x100_core::skill::SkillName> {
        self.found.borrow().skill(id).cloned()
    }

    pub fn commit_target(&self, id: u32) -> Option<x100_core::git::CommitId> {
        self.found.borrow().commit(id).cloned()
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

    pub fn thumbnail_failed(&self, target: &FileTarget) -> bool {
        self.pictures
            .entries
            .iter()
            .any(|entry| &entry.target == target && entry.failed)
    }

    pub fn picture(&mut self, target: &FileTarget, cx: &mut Context<Self>) -> Option<Picture> {
        self.thumbnail(target, None, cx)
    }

    pub(crate) fn thumbnail(
        &mut self,
        target: &FileTarget,
        read: Option<(&str, usize)>,
        cx: &mut Context<Self>,
    ) -> Option<Picture> {
        if !self.pictures.scheduled {
            self.pictures.scheduled = true;
            let session = cx.entity();
            cx.defer(move |cx| session.update(cx, Session::load_thumbnails));
        }
        self.pictures.request(target, read)
    }

    pub(crate) fn retry_thumbnail(&mut self, target: &FileTarget, cx: &mut Context<Self>) -> bool {
        self.thumbnail(target, None, cx);
        if let Some(entry) = self
            .pictures
            .entries
            .iter_mut()
            .find(|e| &e.target == target)
        {
            entry.priority = true;
            entry.pending = true;
            return true;
        }
        false
    }

    fn load_thumbnails(&mut self, cx: &mut Context<Self>) {
        for target in self.pictures.plan(|p| cx.drop_image(p.image, None)) {
            let client = self.client.clone();
            cx.spawn(async move |this, cx| {
                let loaded = picture::load(
                    client,
                    target.clone(),
                    Resolution::Thumbnail,
                    cx.background_executor().clone(),
                )
                .await;
                let _ = this.update(cx, |s, cx| {
                    let error = loaded.as_ref().err().cloned();
                    if let Some((thumbnail, old)) = s.pictures.finish(&target, loaded.ok()) {
                        if let Some(old) = old {
                            cx.drop_image(old.image, None);
                        }
                        if let Some(lb) = s.lightbox() {
                            cx.defer(move |cx| lb.update(cx, |lb, cx| lb.refresh(thumbnail, cx)));
                        }
                    } else if let Some(error) = error
                        && !s
                            .pictures
                            .entries
                            .iter()
                            .any(|e| e.target == target && e.pending)
                        && let Some(lb) = s.lightbox()
                    {
                        cx.defer(move |cx| {
                            lb.update(cx, |lb, cx| lb.retry_failed(&target, error, cx))
                        });
                    }
                    if s.pictures.entries.iter().any(|e| e.priority && !e.loading) {
                        s.load_thumbnails(cx);
                    }
                    cx.emit(SessionEvent::Preview);
                });
            })
            .detach();
        }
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
                let mut out = picture.as_ref().clone();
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
        picture: picture.map(Box::new),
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

    fn shot(index: usize) -> FileTarget {
        FileTarget::main(ProjectId::from_u128(1), format!("shot-{index}.png"), None)
    }

    fn pixel(red: u8) -> Picture {
        Picture::from_rgba("shot.png".into(), 1, 1, vec![red, 0, 0, 255]).unwrap()
    }

    #[test]
    fn another_read_refreshes_the_same_target_once_across_old_and_new_summaries() {
        let mut cache = Pictures::default();
        let target = shot(1);
        let first = Some(("fold:run-a", 1));
        let again = Some(("fold:run-a", 2));
        let later = Some(("work:run-a:next", 1));
        assert!(cache.request(&target, first).is_none());
        assert_eq!(cache.plan(drop), std::slice::from_ref(&target));
        cache.finish(&target, Some(pixel(10)));

        cache.request(&target, again);
        cache.request(&target, first);
        assert_eq!(cache.plan(drop), std::slice::from_ref(&target));
        cache.request(&target, later);
        assert!(cache.plan(drop).is_empty());
        cache.finish(&target, Some(pixel(20)));
        let before = cache.request(&target, later).unwrap();
        assert_eq!(before.image.as_bytes(0).unwrap(), &[0, 0, 10, 255]);
        assert_eq!(cache.plan(drop), std::slice::from_ref(&target));
        let (updated, replaced) = cache.finish(&target, Some(pixel(30))).unwrap();
        assert_eq!(replaced.unwrap().image.id, before.image.id);
        assert_eq!(updated.image.as_bytes(0).unwrap(), &[0, 0, 30, 255]);
        for read in [first, again, later, None] {
            let current = cache.request(&target, read).unwrap();
            assert_eq!(current.image.as_bytes(0).unwrap(), &[0, 0, 30, 255]);
            assert!(cache.plan(drop).is_empty());
        }
    }

    #[test]
    fn a_failed_thumbnail_retries_on_another_read_without_reloading_on_each_draw() {
        let mut cache = Pictures::default();
        let target = shot(1);
        let read = Some(("fold", 1));
        cache.request(&target, read);
        assert_eq!(cache.plan(drop), std::slice::from_ref(&target));
        cache.finish(&target, None);
        for _ in 0..5 {
            assert!(cache.request(&target, read).is_none());
            assert!(cache.plan(drop).is_empty());
        }
        cache.request(&target, Some(("fold", 2)));
        assert_eq!(cache.plan(drop), std::slice::from_ref(&target));
        cache.finish(&target, Some(pixel(42)));
        assert!(cache.request(&target, read).is_some());
    }

    #[test]
    fn an_oversized_strip_settles_and_scrolling_evicts_only_hidden_thumbnails() {
        let mut cache = Pictures::default();
        let mut loads = 0;
        for _ in 0..THUMBNAILS {
            for i in 0..THUMBNAILS * 3 {
                cache.request(&shot(i), None);
            }
            let batch = cache.plan(|_| panic!("a visible picture was evicted"));
            assert!(batch.len() <= PARALLEL_LOADS);
            assert_eq!(cache.entries.len(), THUMBNAILS);
            loads += batch.len();
            for target in batch {
                cache.finish(&target, Some(pixel(1)));
            }
        }
        assert_eq!(loads, THUMBNAILS);
        let kept = cache.request(&shot(0), None).unwrap();
        cache.request(&shot(THUMBNAILS), None);
        let mut evicted = Vec::new();
        assert_eq!(cache.plan(|p| evicted.push(p.image.id)), [shot(THUMBNAILS)]);
        assert_eq!(evicted.len(), 1);
        assert_ne!(evicted[0], kept.image.id);
    }
}
