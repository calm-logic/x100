use std::collections::{BTreeSet, HashMap};
use std::future::Future;

use tokio::sync::mpsc::UnboundedSender;
use x100_client::{Change, Client, ClientError};
use x100_core::fold::ProjectPart;
use x100_core::id::{AgentId, CredentialRef, ProjectId};
use x100_core::spec::{SpecList, SpecText};

use crate::draft::{ProjectDrafts, To};
use crate::input::Input;
use crate::logfeed::{CATCH_UP, LogFeed, PAGE, Read};
use crate::msg::Msg;
use crate::remember::Remember;
use crate::thread::ThreadUi;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Tab {
    Chat,
    Agents,
    Specs,
    Tasks,
    Budget,
    Log,
    Preview,
    Settings,
}

pub const TABS: [Tab; 8] = [
    Tab::Chat,
    Tab::Agents,
    Tab::Specs,
    Tab::Tasks,
    Tab::Budget,
    Tab::Log,
    Tab::Preview,
    Tab::Settings,
];

impl Tab {
    pub fn name(self) -> &'static str {
        match self {
            Tab::Chat => "Chat",
            Tab::Agents => "Agents",
            Tab::Specs => "Specs",
            Tab::Tasks => "Tasks",
            Tab::Budget => "Usage",
            Tab::Log => "Log",
            Tab::Preview => "Preview",
            Tab::Settings => "Settings",
        }
    }

    pub fn from_name(name: &str) -> Option<Tab> {
        TABS.into_iter().find(|t| t.name() == name)
    }

    fn shows(self, part: ProjectPart) -> bool {
        matches!(
            (self, part),
            (Tab::Chat, ProjectPart::Chat | ProjectPart::HeldActions)
                | (Tab::Agents, ProjectPart::Team)
                | (Tab::Specs, ProjectPart::Specs)
                | (Tab::Tasks, ProjectPart::Tasks | ProjectPart::Files)
                | (Tab::Budget, ProjectPart::Budget)
                | (Tab::Log, ProjectPart::Log)
                | (Tab::Preview, ProjectPart::Preview)
                | (Tab::Settings, ProjectPart::Settings)
        )
    }
}

pub struct Prompt {
    pub title: String,
    pub input: Input,
    pub masked: bool,
    pub then: Then,
}

#[derive(Debug, Clone)]
pub enum Then {
    NewProjectDir,
    AttachPath(To, u64),
    ProjectEffort,
    MaxDelegationDepth,
    MaxOpenChildren,
    Steer(AgentId),
    Comment(x100_core::comment::Target),
    CredentialName,
    CredentialHosts {
        name: String,
    },
    CredentialCommands {
        name: String,
        hosts: String,
    },
    CredentialValue {
        name: String,
        hosts: String,
        commands: String,
    },
    ReplaceValue(CredentialRef),
    RemoveCredential(CredentialRef),
    TakeBack(std::path::PathBuf),
    DecisionProvider,
    DecisionKey(x100_core::decision::DecisionProvider),
    Integration(crate::integrations::Asked),
    LineComment {
        task: x100_core::id::TaskId,
        at: x100_core::comment::LineRef,
    },
    SendBack(x100_core::id::TaskId),
    CheckCommand,
    EnvironmentHttp {
        environment: x100_core::id::EnvironmentId,
        revision: Option<x100_core::event::Seq>,
    },
    CheckLimit {
        command: String,
    },
    SandboxShow,
    SandboxEnv {
        show: String,
    },
    SandboxRoom {
        show: String,
        env: String,
    },
    Daemon(crate::daemon_settings::Asked),
}

#[derive(Debug, Default)]
pub struct StackUi {
    pub shown: Option<x100_core::fold::Key>,
    pub before: Vec<x100_core::fold::Key>,
    pub appeared: Option<x100_core::time::Timestamp>,
    pub scroll: usize,
    pub visible: usize,
    pub hint: Option<&'static str>,
    pub on_screen: To,
}

pub struct ReviewUi {
    pub task: x100_core::id::TaskId,
    pub page: usize,
    pub diff: Option<Result<x100_core::review::MergeDiff, String>>,
    pub whole: std::collections::BTreeSet<(String, u32, bool)>,
}

pub const ON_THE_NEWEST: usize = usize::MAX / 4;

pub struct RunUi {
    pub key: x100_core::thread::ThreadKey,
    pub from: Tab,
    pub below: (usize, usize),
    pub waits: bool,
    pub thread: ThreadUi,
}

#[derive(Debug, Default)]
pub struct SpecsUi {
    pub list: Option<Result<SpecList, String>>,
    pub open: Option<String>,
    pub at: Option<String>,
    pub text: Option<Result<SpecText, String>>,
    pub files: x100_client::spec_files::SpecFiles,
    pub waiting: Option<x100_core::spec::SpecLink>,
}

pub struct ProjectUi {
    pub id: ProjectId,
    pub tab: Tab,
    pub sel: HashMap<Tab, usize>,
    pub held: HashMap<Tab, (usize, crate::page::Target)>,
    pub off: HashMap<Tab, usize>,
    pub dots: BTreeSet<Tab>,
    pub specs: SpecsUi,
    pub leases: bool,
    pub runs: Vec<RunUi>,
    pub lead_thread: Option<ThreadUi>,
    pub log: LogFeed,
    pub wants_older: bool,
    pub task_runs: Vec<x100_core::thread::ThreadInfo>,
    pub reveal: bool,
    pub anchored: Option<(String, usize)>,
    pub places: HashMap<String, (usize, usize)>,
    pub restoring: Option<(usize, usize)>,
    pub prompt: Option<Prompt>,
    pub thread: Option<(Tab, x100_core::comment::Target)>,
    pub review: Option<ReviewUi>,
    pub stack: StackUi,
    pub files: crate::files::Found,
    pub file: Option<crate::files::FileUi>,
}

impl ProjectUi {
    pub(crate) fn new(id: ProjectId, tab: Tab) -> ProjectUi {
        ProjectUi {
            id,
            tab,
            sel: HashMap::new(),
            held: HashMap::new(),
            off: HashMap::new(),
            dots: BTreeSet::new(),
            specs: SpecsUi::default(),
            leases: false,
            runs: Vec::new(),
            lead_thread: None,
            log: LogFeed::default(),
            wants_older: false,
            reveal: false,
            anchored: None,
            places: HashMap::new(),
            restoring: None,
            task_runs: Vec::new(),
            prompt: None,
            thread: None,
            review: None,
            stack: StackUi::default(),
            files: Default::default(),
            file: None,
        }
    }

    pub fn threads_mut(&mut self) -> impl Iterator<Item = &mut ThreadUi> {
        self.lead_thread
            .iter_mut()
            .chain(self.runs.iter_mut().map(|r| &mut r.thread))
    }

    pub fn run(&self) -> Option<&RunUi> {
        self.runs.last().filter(|_| self.tab == Tab::Agents)
    }

    pub fn shown_file(&self) -> Option<&crate::files::FileUi> {
        self.file.as_ref().filter(|f| f.tab == self.tab)
    }

    pub fn open_thread(&self) -> Option<x100_core::comment::Target> {
        self.thread
            .as_ref()
            .filter(|(tab, _)| *tab == self.tab)
            .map(|(_, on)| on.clone())
    }
}

pub enum Where {
    Projects,
    New,
    Daemon(Box<crate::daemon_settings::DaemonUi>),
    Project(Box<ProjectUi>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub error: bool,
}

const ROOM_EVERY: std::time::Duration = std::time::Duration::from_secs(5);
const TOOLS_EVERY: std::time::Duration = std::time::Duration::from_secs(30);

pub struct App {
    pub client: Client,
    pub(crate) handle: tokio::runtime::Handle,
    pub(crate) tx: UnboundedSender<Msg>,
    pub at: Where,
    pub list_sel: usize,
    pub picker: x100_client::project_picker::ProjectPicker,
    pub notice: Option<Notice>,
    pub quit: bool,
    pub body: (u16, u16),
    pub(crate) remember: Remember,
    next_token: u64,
    pub integrations: crate::integrations::Integrations,
    pub room: Option<x100_proto::MachineRoom>,
    pub tools: Option<(ProjectId, x100_core::tool_usage::ToolUsage)>,
    pub(crate) open: x100_client::waiting::Open,
    pub(crate) stopping: bool,
    pub roadmaps: HashMap<ProjectId, x100_client::roadmap::Folding>,
    pub collapsed: HashMap<ProjectId, BTreeSet<x100_core::id::RunId>>,
    pub copies: Vec<String>,
    pub(crate) drafts: HashMap<ProjectId, ProjectDrafts>,
    pub clock: std::sync::Arc<dyn x100_core::time::Clock>,
}

impl App {
    pub fn new(
        client: Client,
        handle: tokio::runtime::Handle,
        tx: UnboundedSender<Msg>,
        remember: Remember,
    ) -> App {
        let mut app = App {
            client,
            handle,
            tx,
            at: Where::Projects,
            list_sel: 0,
            picker: Default::default(),
            notice: None,
            quit: false,
            body: (100, 30),
            remember,
            next_token: 1,
            integrations: Default::default(),
            room: None,
            tools: None,
            open: Default::default(),
            stopping: false,
            roadmaps: HashMap::new(),
            collapsed: HashMap::new(),
            copies: Vec::new(),
            drafts: HashMap::new(),
            clock: std::sync::Arc::new(crate::clock::WallClock),
        };
        app.refresh_open();
        app.at = app.opening();
        app.ensure_lead();
        app.read_spec_files();
        if let Where::Project(ui) = &app.at {
            let tab = ui.tab;
            app.set_tab(tab);
        }
        app
    }

    fn opening(&mut self) -> Where {
        let r = self.remember.read();
        let held = self
            .client
            .with_state(|s| s.projects.keys().copied().collect::<Vec<_>>());
        if let Some(id) = r.project.filter(|p| held.contains(p)) {
            let tab = r
                .tab
                .as_deref()
                .and_then(Tab::from_name)
                .unwrap_or(Tab::Chat);
            return Where::Project(Box::new(ProjectUi::new(id, tab)));
        }
        if held.is_empty() {
            Where::New
        } else {
            Where::Projects
        }
    }

    pub fn open_project(&mut self, id: ProjectId) {
        let ui = ProjectUi::new(id, Tab::Chat);
        self.at = Where::Project(Box::new(ui));
        self.reopen_drafts();
        self.ensure_lead();
        self.saved();
        self.sync_log_for(id);
        self.read_spec_files();
    }

    fn ensure_lead(&mut self) {
        let Some(ui) = self.project_ui() else { return };
        if ui.lead_thread.is_some() {
            return;
        }
        let id = ui.id;
        let Some(project_lead) = self
            .client
            .project(id)
            .and_then(|p| p.project().map(|r| r.lead))
        else {
            return;
        };
        let mut thread = ThreadUi::open(self.linked(id), project_lead);
        thread.follow_lead();
        self.project_ui_mut().unwrap().lead_thread = Some(thread);
    }

    pub(crate) fn linked(&mut self, project: ProjectId) -> crate::thread::Linked {
        crate::thread::Linked {
            client: self.client.clone(),
            project,
            token: self.fresh_token(),
            tx: self.tx.clone(),
            handle: self.handle.clone(),
        }
    }

    pub fn project_ui(&self) -> Option<&ProjectUi> {
        match &self.at {
            Where::Project(ui) => Some(ui),
            _ => None,
        }
    }

    pub fn project_ui_mut(&mut self) -> Option<&mut ProjectUi> {
        match &mut self.at {
            Where::Project(ui) => Some(ui),
            _ => None,
        }
    }

    pub fn saved(&self) {
        match &self.at {
            Where::Project(ui) => self.remember.write(Some(ui.id), ui.tab.name()),
            _ => self.remember.write(None, ""),
        }
    }

    pub fn shown(&self, tab: Tab) -> bool {
        tab != Tab::Specs
            || self
                .project_ui()
                .is_none_or(|ui| self.specs_on(ui.id) && ui.specs.files.shown())
    }

    pub fn set_tab(&mut self, tab: Tab) {
        if !self.shown(tab) {
            return;
        }
        let Some(ui) = self.project_ui_mut() else {
            return;
        };
        ui.tab = tab;
        ui.dots.remove(&tab);
        let id = ui.id;
        self.saved();
        match tab {
            Tab::Log => self.sync_log_for(id),
            Tab::Budget => {
                self.ask_room(std::time::Duration::ZERO);
                self.ask_tools(id, std::time::Duration::ZERO);
            }
            Tab::Specs => self.load_specs(id),
            Tab::Settings => {
                self.integrations.projects = None;
                self.look_around();
                self.sync_homebox_projects();
            }
            _ => {}
        }
    }

    fn ask_tools(&mut self, project: ProjectId, after: std::time::Duration) {
        let (client, tx) = (self.client.clone(), self.tx.clone());
        self.handle.spawn(async move {
            tokio::time::sleep(after).await;
            let asked = x100_proto::ReadToolUsage {
                project,
                agent: None,
            };
            let _ = tx.send(Msg::Tools(project, client.request(asked).await));
        });
    }

    fn ask_room(&mut self, after: std::time::Duration) {
        let (client, tx) = (self.client.clone(), self.tx.clone());
        self.handle.spawn(async move {
            tokio::time::sleep(after).await;
            let _ = tx.send(Msg::Room(client.machine_room().await));
        });
    }

    pub fn fresh_token(&mut self) -> u64 {
        self.next_token += 1;
        self.next_token
    }

    pub fn info(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice {
            text: text.into(),
            error: false,
        });
    }

    pub fn copy_selected(&mut self) {
        let Some(crate::page::Target::Message(text)) = self.selected() else {
            return self.fail("Select a message to copy it");
        };
        if !crate::clipboard::available(std::env::var("TERM").ok().as_deref()) {
            return self.fail("This terminal takes no clipboard copy");
        }
        self.copies.push(text);
        self.notice = Some(Notice {
            text: "Copied the message".into(),
            error: false,
        });
    }

    pub fn fail(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice {
            text: text.into(),
            error: true,
        });
    }

    pub fn spawn<F>(&self, work: F)
    where
        F: Future<Output = Result<String, ClientError>> + Send + 'static,
    {
        let tx = self.tx.clone();
        self.handle.spawn(async move {
            let msg = match work.await {
                Ok(text) if text.is_empty() => return,
                Ok(text) => Msg::Notice(text),
                Err(e) => Msg::Notice(format!("! {e}")),
            };
            let _ = tx.send(msg);
        });
    }

    pub fn on_msg(&mut self, msg: Msg) {
        match msg {
            Msg::Sent {
                project,
                target,
                draft,
                result,
            } => self.sent(project, target, *draft, result),
            Msg::Notice(text) => match text.strip_prefix("! ") {
                Some(e) => self.fail(e.to_owned()),
                None => self.info(text),
            },
            Msg::Started(Ok(id)) => {
                self.notice = None;
                self.picker = Default::default();
                self.open_project(id);
            }
            Msg::Started(Err(e)) => {
                self.picker.busy = false;
                self.picker.error = Some(e.to_string());
            }
            Msg::Uploaded {
                project,
                draft,
                result,
            } => self.uploaded(project, draft, result),
            Msg::Log {
                project,
                read,
                result,
            } => self.log_arrived(project, read, result),
            Msg::Diff {
                project,
                task,
                page,
                result,
            } => self.diff_arrived(project, task, page, result),
            Msg::Specs { project, result } => self.specs_arrived(project, result),
            Msg::SpecFiles {
                project,
                at,
                result,
            } => self.spec_files_arrived(project, &at, result),
            Msg::SpecText { project, result } => self.spec_text_arrived(project, result),
            Msg::Threads { token, result } => {
                let client = self.client.clone();
                if let Some((t, project)) = self.thread_mut(token) {
                    client.with_state(|s| {
                        if let Some(p) = s.projects.get(&project) {
                            t.threads_arrived(result, p, &s.daemon);
                        }
                    });
                }
            }
            Msg::TaskRuns {
                project,
                task,
                result,
            } => {
                if let Some(ui) = self.project_ui_mut()
                    && ui.id == project
                    && ui.open_thread() == Some(x100_core::comment::Target::Task(task))
                    && let Ok(runs) = result
                {
                    ui.task_runs = runs;
                }
            }
            Msg::OlderRun { token, key, result } => {
                if let Some((thread, _)) = self.thread_mut(token) {
                    thread.older_arrived(key, result);
                }
            }
            Msg::ThreadFollow { token, key, notice } => {
                if let Some((t, _)) = self.thread_mut(token) {
                    t.following(&key, notice);
                }
            }
            Msg::ThreadRow { token, key, row } => {
                if let Some((t, _)) = self.thread_mut(token) {
                    t.row(&key, *row);
                }
            }
            Msg::LeadRow { token, row } => {
                if let Some((t, _)) = self.thread_mut(token) {
                    t.lead_row(*row);
                }
            }
            Msg::TerminalOpened { token, lease } => {
                if let Some((o, _)) = self.thread_mut(token) {
                    o.terminal_opened(lease);
                }
            }
            Msg::Chunk {
                token,
                lease,
                chunk,
            } => {
                if let Some((o, _)) = self.thread_mut(token) {
                    o.chunk(lease, chunk);
                }
            }
            Msg::Integration(arrived) => self.integration_arrived(arrived),
            Msg::DaemonSetting { field, result } => self.daemon_setting_answered(field, result),
            Msg::FilesFound {
                project,
                from,
                paths,
                found,
            } => self.files_found(project, from, paths, found),
            Msg::FileRead {
                project,
                found,
                offset,
                result,
            } => self.file_read(project, found, offset, result),
            Msg::Room(room) => {
                self.room = room.ok();
                if self.project_ui().is_some_and(|ui| ui.tab == Tab::Budget) {
                    self.ask_room(ROOM_EVERY);
                }
            }
            Msg::Tools(project, usage) => {
                if let Ok(usage) = usage {
                    self.tools = Some((project, usage));
                }
                if self
                    .project_ui()
                    .is_some_and(|ui| ui.id == project && ui.tab == Tab::Budget)
                {
                    self.ask_tools(project, TOOLS_EVERY);
                }
            }
            Msg::TerminalRefused {
                token,
                lease,
                no_terminal,
                error,
            } => {
                if let Some((o, _)) = self.thread_mut(token) {
                    o.terminal_refused(lease, no_terminal, &error);
                }
            }
        }
    }

    fn thread_mut(&mut self, token: u64) -> Option<(&mut ThreadUi, ProjectId)> {
        let ui = self.project_ui_mut()?;
        let id = ui.id;
        ui.threads_mut()
            .find(|t| t.token() == token)
            .map(|t| (t, id))
    }

    fn refresh_open(&mut self) {
        self.client
            .with_state(|s| self.open.update(&s.projects, &s.daemon));
    }

    pub fn on_change(&mut self, change: &Change) {
        self.refresh_open();
        self.ensure_lead();
        self.review_stale();
        if let (Change::Reset, Some(ui)) = (change, self.project_ui_mut()) {
            ui.specs.files.forget();
        }
        let moved = x100_client::found_files::Moved::by(change);
        if let Some(ui) = self.project_ui_mut().filter(|ui| moved.reaches(ui.id)) {
            ui.files.look_again();
        }
        self.read_spec_files();
        match change {
            Change::Reset => {
                self.sync_homebox_projects();
                if let Some(ui) = self.project_ui_mut() {
                    for t in ui.threads_mut() {
                        t.relist();
                    }
                    ui.log.reset();
                    let id = ui.id;
                    self.sync_log_for(id);
                }
            }
            Change::Project { project, changes } => {
                let parts: Vec<_> = changes.parts.iter().copied().collect();
                self.specs_changed(*project, &parts);
                let Some(ui) = self.project_ui_mut() else {
                    return;
                };
                if ui.id != *project {
                    return;
                }
                for tab in TABS {
                    if tab != ui.tab && changes.parts.iter().any(|p| tab.shows(*p)) {
                        ui.dots.insert(tab);
                    }
                }
                let id = ui.id;
                if changes.parts.contains(&x100_core::fold::ProjectPart::Team) {
                    for t in ui.threads_mut() {
                        t.relist();
                    }
                }
                self.sync_log_for(id);
            }
            Change::Daemon(_) => self.sync_homebox_projects(),
            Change::Connection { .. } => {}
        }
    }

    pub fn sync_log_for(&mut self, id: ProjectId) {
        let client = self.client.clone();
        let tx = self.tx.clone();
        let handle = self.handle.clone();
        let held = client.project(id).and_then(|p| p.seq());
        let Some(ui) = self.project_ui_mut() else {
            return;
        };
        if ui.id != id || ui.tab != Tab::Log {
            return;
        }
        let wants = ui.wants_older;
        let Some(read) = ui.log.next_read(held, wants) else {
            return;
        };
        ui.wants_older = false;
        handle.spawn(async move {
            let result = match read {
                Read::First => client.read_events_before(id, None, PAGE).await,
                Read::After(n) => client.read_events_after(id, Some(n), CATCH_UP).await,
                Read::Before(o) => client.read_events_before(id, Some(o), PAGE).await,
            };
            let _ = tx.send(Msg::Log {
                project: id,
                read,
                result,
            });
        });
    }

    fn log_arrived(
        &mut self,
        project: ProjectId,
        read: Read,
        result: Result<
            Vec<x100_core::event::Envelope<x100_core::event::ProjectEvent>>,
            ClientError,
        >,
    ) {
        let client = self.client.clone();
        let Some(ui) = self.project_ui_mut().filter(|u| u.id == project) else {
            return;
        };
        match result {
            Ok(events) => client.with_state(|s| {
                if let Some(p) = s.projects.get(&project) {
                    ui.log.ingest(read, events, p, &s.daemon);
                }
            }),
            Err(e) => {
                ui.log.failed();
                self.fail(e.to_string());
                return;
            }
        }
        self.sync_log_for(project);
    }

    pub fn start_project(&mut self, source: x100_proto::ProjectSource) {
        self.picker.busy = true;
        let client = self.client.clone();
        let tx = self.tx.clone();
        self.handle.spawn(async move {
            let _ = tx.send(Msg::Started(client.create_project(source).await));
        });
    }
}
