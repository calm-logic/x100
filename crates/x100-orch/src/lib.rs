mod access;
mod admit;
mod after_merge;
mod branches;
mod builder;
mod builder_issues;
mod buildout;
mod check;
mod command_sandbox;
mod comments;
mod connection;
mod control;
mod ctx;
mod decide;
mod desk;
mod egress;
mod elsewhere;
mod environment_http;
mod evidence;
mod fleet;
mod gate;
mod ids;
mod images;
mod integrate;
mod jobs;
mod machines;
mod mcp;
mod merging;
mod oneoff;
pub mod pack;
mod processes;
mod project;
mod recall;
mod recover;
mod redact;
mod reflect;
mod remote;
mod retry;
mod room;
mod route;
mod sandbox;
mod settle;
mod shelf;
mod spec;
mod specs;
mod steer;
mod store;
#[cfg(feature = "testing")]
mod testing;
mod tools;
mod tree;
mod triage;
mod turns;
mod uploads;
mod watchdog;
mod workdir;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock, Weak};

use tokio::sync::{mpsc, oneshot};
use x100_core::action::Decision;
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::id::{
    ActionId, AgentId, FileId, HarnessId, JobId, MachineId, MessageId, ProjectId, TaskId,
};
use x100_core::job::{DaemonJob, Job, ProjectJob};
use x100_core::party::Actor;
use x100_core::run::Lease;
use x100_core::settings::DaemonSettings;
use x100_core::time::{Clock, Timestamp};
use x100_core::wait::Wait;
use x100_harness::Harness;
use x100_harness::terminal::Size;
use x100_jobs::Scheduler;
use x100_router::Installed;
use x100_store::{DaemonLog, ProjectStore};

pub use access::Private;
pub use builder::{BuilderVerdict, Refused, Sent};
pub use desk::hold::HOLD as WAIT_HOLD;
pub use desk::{Desk, Refusal};
pub use egress::EgressEnd;
pub use elsewhere::{Answered, Computers};
pub use ids::new_id;
pub use machines::Machines;
pub use mcp::ToolServer;
#[cfg(feature = "testing")]
pub use processes::BeforeForget;
pub use processes::{ProcessRegistry, Reaped};
pub use recover::recover;
pub use room::{RoomProbe, measure_room};
pub use sandbox::{Containment, ensure_slots};
pub use tools::{READ_IMAGE_MAX, READ_IMAGES};

use ctx::ProjectCtx;
use store::blocking;
use x100_vault::Redactor;

fn with_processes(s: &ProjectState) -> Vec<AgentId> {
    s.agents()
        .filter(|a| !a.processes.is_empty())
        .map(|a| a.id)
        .collect()
}

async fn told_of_stopped_processes(ctx: &Arc<ProjectCtx>, had: Vec<AgentId>) {
    let ctx = Arc::clone(ctx);
    let told =
        blocking(move || ctx.commit(|s, clock| (recover::told_of_the_restart(s, clock, had), ())))
            .await;
    if let Err(e) = told {
        eprintln!("x100: word that a restart stopped processes is not in the log: {e}");
    }
}

pub(crate) async fn processes_ended(
    ctx: &Arc<ProjectCtx>,
    ended: Vec<(AgentId, Vec<x100_core::process::ProcessName>)>,
) {
    let events: ctx::Events = ended
        .into_iter()
        .flat_map(|(agent, names)| {
            names.into_iter().map(move |name| {
                (
                    Actor::Daemon,
                    x100_core::event::ProjectEvent::ProcessStopped {
                        agent,
                        name,
                        end: x100_core::process::ProcessEnd::SandboxDestroyed,
                    },
                )
            })
        })
        .collect();
    if events.is_empty() {
        return;
    }
    let ctx = Arc::clone(ctx);
    if let Err(e) = blocking(move || ctx.writer().append(events).map(drop)).await {
        eprintln!("x100: the end of a sandbox's processes is not in the log: {e}");
    }
}

fn split(decided: Result<ctx::Events, Refused>) -> (ctx::Events, Result<(), Refused>) {
    match decided {
        Ok(events) => (events, Ok(())),
        Err(e) => (Vec::new(), Err(e)),
    }
}

pub type Settings = Arc<dyn Fn() -> DaemonSettings + Send + Sync>;

pub struct Config {
    pub clock: Arc<dyn Clock>,
    pub harnesses: HashMap<HarnessId, Arc<dyn Harness>>,
    pub machine: MachineId,
    pub daemon: DaemonLog,
    pub daemon_jobs: Scheduler<DaemonState>,
    pub settings: Settings,
    pub processes: Arc<ProcessRegistry>,
    pub desk: Arc<Desk>,
    pub containment: Containment,
    pub redactor: Redactor,
    pub serial: bool,
    pub room: RoomProbe,
    pub room_recheck: std::time::Duration,
    pub wait_hold: std::time::Duration,
    pub data_dir: std::path::PathBuf,
    pub machines: Machines,
}

pub(crate) struct Shared {
    pub projects: Weak<Projects>,
    pub clock: Arc<dyn Clock>,
    pub harnesses: RwLock<HashMap<HarnessId, Arc<dyn Harness>>>,
    pub machine: MachineId,
    pub daemon: DaemonLog,
    pub daemon_jobs: Scheduler<DaemonState>,
    pub fleet: fleet::Fleet,
    pub settings: Settings,
    pub processes: Arc<ProcessRegistry>,
    pub desk: Arc<Desk>,
    pub sandboxes: Arc<sandbox::Sandboxes>,
    pub redactor: Redactor,
    pub serial: bool,
    pub room: RoomProbe,
    pub room_recheck: std::time::Duration,
    pub wait_hold: std::time::Duration,
    pub data_dir: std::path::PathBuf,
    pub machines: Machines,
    pub in_flight: Mutex<HashMap<ActionId, admit::LetOut>>,
    pub blocks: Mutex<()>,
    pub checks: tokio::sync::Semaphore,
    pub cleaning: tokio::sync::Mutex<()>,
    pub turns_held: AtomicBool,
    pub draining: AtomicBool,
    #[cfg(feature = "testing")]
    pub testing: testing::Hooks,
}

impl Shared {
    pub fn harness(&self, id: HarnessId) -> Option<Arc<dyn Harness>> {
        self.harnesses
            .read()
            .expect("harnesses lock")
            .get(&id)
            .cloned()
    }

    pub fn installed(&self) -> Installed {
        Installed {
            machine: self.machine,
            harnesses: self
                .harnesses
                .read()
                .expect("harnesses lock")
                .keys()
                .copied()
                .collect(),
        }
    }
}

pub(crate) const PREVIEW_PROCESS: &str = "x100-preview";

#[derive(Debug, thiserror::Error)]
pub enum PreviewError {
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    WrongState(String),
    #[error("{0}")]
    Unavailable(String),
    #[error("{0}")]
    Store(#[from] x100_store::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the connection has already ended")]
pub struct NotLive;

type Projects = Mutex<HashMap<ProjectId, ProjectHandle>>;

pub(crate) struct ProjectHandle {
    ctx: Arc<ProjectCtx>,
    ctl: mpsc::UnboundedSender<project::Ctl>,
    task: tokio::task::JoinHandle<()>,
}

#[derive(Clone)]
pub struct Orchestrator {
    shared: Arc<Shared>,
    projects: Arc<Projects>,
}

impl Orchestrator {
    pub fn new(config: Config) -> Self {
        if let Err(e) = x100_skills::Skills::library(&config.data_dir).ensure_library() {
            eprintln!("x100: could not seed skills library: {e}");
        }
        if let Err(e) = x100_skills::prune_assets(&config.data_dir) {
            eprintln!("x100: could not remove stale skill assets: {e}");
        }
        let sandboxes = Arc::new(sandbox::Sandboxes::new(
            config.containment,
            Arc::clone(&config.processes),
        ));
        config.desk.attach(Arc::clone(&sandboxes));
        let desk = Arc::clone(&config.desk);
        let projects: Arc<Projects> = Arc::default();
        let made = Self {
            shared: Arc::new(Shared {
                projects: Arc::downgrade(&projects),
                fleet: fleet::Fleet::new(Arc::clone(&config.clock)),
                clock: config.clock,
                harnesses: RwLock::new(config.harnesses),
                machine: config.machine,
                daemon: config.daemon,
                daemon_jobs: config.daemon_jobs,
                settings: config.settings,
                processes: config.processes,
                desk: config.desk,
                sandboxes,
                redactor: config.redactor,
                serial: config.serial,
                room: config.room,
                room_recheck: config.room_recheck,
                wait_hold: config.wait_hold,
                data_dir: config.data_dir,
                machines: config.machines,
                in_flight: Mutex::new(HashMap::new()),
                blocks: Mutex::new(()),
                checks: tokio::sync::Semaphore::new(check::AT_ONCE),
                cleaning: tokio::sync::Mutex::new(()),
                turns_held: AtomicBool::new(false),
                draining: AtomicBool::new(false),
                #[cfg(feature = "testing")]
                testing: testing::Hooks::default(),
            }),
            projects,
        };
        desk.attach_shared(Arc::downgrade(&made.shared));
        made
    }

    pub fn attach(&self, project: ProjectId, store: ProjectStore, jobs: Scheduler<ProjectState>) {
        let ctx = ProjectCtx::new(
            project,
            store,
            self.shared.data_dir.clone(),
            Arc::clone(&self.shared.clock),
            Arc::clone(&self.shared.settings),
            jobs,
        );
        let (ctl, task) = project::spawn(Arc::clone(&self.shared), Arc::clone(&ctx));
        let _ = ctx.ctl.set(ctl.downgrade());
        remote::look_up_unfinished(&self.shared, &ctx);
        if let Some(integrations) = self.shared.desk.integrations() {
            let ctx_pull = Arc::clone(&ctx);
            let settings = (self.shared.settings)();
            tokio::spawn(async move {
                integrate::maybe_auto_pull(&ctx_pull, Some(integrations.as_ref()), &settings).await;
            });
        }
        self.projects
            .lock()
            .expect("projects lock")
            .insert(project, ProjectHandle { ctx, ctl, task });
    }

    fn ctx(&self, project: ProjectId) -> Result<Arc<ProjectCtx>, Refused> {
        self.projects
            .lock()
            .expect("projects lock")
            .get(&project)
            .map(|p| Arc::clone(&p.ctx))
            .ok_or_else(|| Refused::NotFound(format!("no project {project}")))
    }

    fn ctl(&self, project: ProjectId) -> Option<mpsc::UnboundedSender<project::Ctl>> {
        self.projects
            .lock()
            .expect("projects lock")
            .get(&project)
            .map(|p| p.ctl.clone())
    }

    pub async fn agents(&self) -> Vec<x100_core::outside::ProjectAgents> {
        let shared = Arc::clone(&self.shared);
        blocking(move || shared.agents_here(None)).await
    }

    pub async fn take_in(&self, message: x100_core::outside::OutsideMessage) -> Result<(), String> {
        let shared = Arc::clone(&self.shared);
        blocking(move || shared.take_in(&message)).await
    }

    pub async fn send_chat(
        &self,
        project: ProjectId,
        body: String,
        attachments: Vec<FileId>,
        in_reply_to: Option<MessageId>,
    ) -> Result<Sent, Refused> {
        self.send_chat_with(project, body, attachments, in_reply_to, None)
            .await
    }

    pub async fn send_chat_with(
        &self,
        project: ProjectId,
        body: String,
        attachments: Vec<FileId>,
        in_reply_to: Option<MessageId>,
        pick: Option<x100_core::message::ChatPick>,
    ) -> Result<Sent, Refused> {
        self.send_chat_in(project, body, attachments, in_reply_to, pick, None)
            .await
    }

    pub async fn send_chat_in(
        &self,
        project: ProjectId,
        body: String,
        attachments: Vec<FileId>,
        in_reply_to: Option<MessageId>,
        pick: Option<x100_core::message::ChatPick>,
        target: Option<x100_core::message::ChatTarget>,
    ) -> Result<Sent, Refused> {
        let ctx = self.ctx(project)?;
        let daemon = self.shared.daemon.clone();
        let private = self.shared.sandboxes.private().clone();
        blocking(move || {
            builder::send_chat(
                &ctx,
                &daemon,
                &private,
                body,
                attachments,
                in_reply_to,
                pick,
                target,
            )
        })
        .await
    }

    pub async fn revoke_access(
        &self,
        project: ProjectId,
        path: std::path::PathBuf,
    ) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || builder::revoke_access(&ctx, &path)).await?;
        if let Some(ctl) = self.ctl(project) {
            let (ack, done) = oneshot::channel();
            if ctl.send(project::Ctl::TakeBack(ack)).is_ok() {
                let _ = done.await;
            }
        }
        Ok(())
    }

    pub async fn edit_conversation(
        &self,
        project: ProjectId,
        target: x100_core::message::ChatTarget,
        edit: x100_core::message::ConversationEdit,
    ) -> Result<x100_core::message::ChatTarget, Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || builder::edit_conversation(&ctx, target, edit)).await
    }

    pub async fn rename(&self, project: ProjectId, name: String) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || builder::rename(&ctx, name)).await
    }

    pub async fn comment(
        &self,
        project: ProjectId,
        on: x100_core::comment::Target,
        body: String,
        in_reply_to: Option<x100_core::id::CommentId>,
        at: Option<x100_core::comment::LineRef>,
    ) -> Result<x100_core::id::CommentId, Refused> {
        self.comment_with_evidence(project, on, body, in_reply_to, at, Vec::new())
            .await
            .map(|(id, _)| id)
    }

    pub async fn comment_with_evidence(
        &self,
        project: ProjectId,
        on: x100_core::comment::Target,
        body: String,
        in_reply_to: Option<x100_core::id::CommentId>,
        at: Option<x100_core::comment::LineRef>,
        evidence: Vec<x100_core::evidence::EvidenceDraft>,
    ) -> Result<(x100_core::id::CommentId, Vec<x100_core::id::EvidenceId>), Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || builder::comment(&ctx, on, body, in_reply_to, at, evidence)).await
    }

    pub async fn merge_diff(
        &self,
        project: ProjectId,
        task: TaskId,
        page: usize,
        credentials: x100_store::git::CredentialFiles,
    ) -> Result<x100_core::review::MergeDiff, Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || builder::merge_diff(&ctx, task, page, credentials)).await
    }

    pub async fn list_specs(
        &self,
        project: ProjectId,
    ) -> Result<x100_core::spec::SpecList, Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || specs::list(&ctx)).await
    }

    pub async fn spec_file(
        &self,
        project: ProjectId,
        path: String,
    ) -> Result<x100_core::spec::SpecText, Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || specs::read(&ctx, &path)).await
    }

    pub async fn send_back(
        &self,
        project: ProjectId,
        task: TaskId,
        note: String,
    ) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || builder::send_back(&ctx, task, note)).await
    }

    pub async fn set_task_size(
        &self,
        project: ProjectId,
        task: TaskId,
        size: x100_core::size::Size,
        why: String,
    ) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || builder::set_task_size(&ctx, task, size, why)).await
    }

    pub async fn look_again(
        &self,
        project: ProjectId,
        task: TaskId,
        note: String,
    ) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || builder::look_again(&ctx, task, note)).await
    }

    pub async fn review(
        &self,
        project: ProjectId,
        task: TaskId,
        verdict: builder::BuilderVerdict,
    ) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        let c = Arc::clone(&ctx);
        let lands = blocking(move || builder::review(&c, task, verdict)).await?;
        if let Some(key) = lands {
            check::drive(Arc::clone(&self.shared), ctx, key).await;
        }
        Ok(())
    }

    pub async fn check_again(&self, project: ProjectId, task: TaskId) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        let c = Arc::clone(&ctx);
        let key = blocking(move || builder::check_again(&c, task)).await?;
        check::drive(Arc::clone(&self.shared), ctx, key).await;
        Ok(())
    }

    pub async fn skills(
        &self,
        project: Option<ProjectId>,
        scope: Option<x100_core::skill::SkillScope>,
    ) -> Result<Vec<x100_skills::Skill>, Refused> {
        let project_dir = match project {
            Some(id) => Some(self.ctx(id)?.store.dir.clone()),
            None => None,
        };
        let data_dir = self.shared.data_dir.clone();
        let placing = self.shared.sandboxes.placing();
        blocking(move || shelf::skills(&data_dir, placing, project_dir.as_deref(), scope)).await
    }

    pub async fn read_skill(
        &self,
        project: Option<ProjectId>,
        scope: Option<x100_core::skill::SkillScope>,
        name: x100_core::skill::SkillName,
    ) -> Result<x100_skills::Skill, Refused> {
        let project_dir = match project {
            Some(id) => Some(self.ctx(id)?.store.dir.clone()),
            None => None,
        };
        let data_dir = self.shared.data_dir.clone();
        let placing = self.shared.sandboxes.placing();
        blocking(move || {
            shelf::read_skill(&data_dir, placing, project_dir.as_deref(), scope, &name)
        })
        .await
    }

    pub async fn write_skill(
        &self,
        project: Option<ProjectId>,
        scope: x100_core::skill::SkillScope,
        name: x100_core::skill::SkillName,
        text: String,
        base_revision: Option<x100_core::git::CommitId>,
    ) -> Result<(x100_core::skill::SkillVersion, x100_core::git::CommitId), Refused> {
        let ctx = match project {
            Some(id) => Some(self.ctx(id)?),
            None => None,
        };
        let data_dir = self.shared.data_dir.clone();
        blocking(move || {
            shelf::write_skill(&data_dir, ctx.as_deref(), scope, name, text, base_revision)
        })
        .await
    }

    pub async fn reflect(&self, project: ProjectId) -> Result<TaskId, Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || reflect::reflect(&ctx)).await
    }

    pub async fn cancel_job(&self, project: ProjectId, job: JobId) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || builder::cancel_job(&ctx, job)).await
    }

    pub async fn job_fired(
        &self,
        project: ProjectId,
        job: Job<ProjectJob>,
        at: Timestamp,
    ) -> Result<(), Refused> {
        let ctl = self
            .ctl(project)
            .ok_or_else(|| Refused::NotFound(format!("no project {project}")))?;
        let (ack, done) = oneshot::channel();
        ctl.send(project::Ctl::Fired { job, at, ack })
            .map_err(|_| Refused::WrongState("the project's turn loop has stopped".into()))?;
        done.await
            .map_err(|_| Refused::WrongState("the project's turn loop has stopped".into()))
    }

    pub fn waits(&self, project: ProjectId, agent: AgentId) -> Option<Vec<Wait>> {
        let ctx = self.ctx(project).ok()?;
        ctx.store
            .log
            .with_state(|s| s.agent(agent).map(|a| a.waits.values().cloned().collect()))
    }

    pub async fn interrupt_turn(
        &self,
        project: ProjectId,
        agent: x100_core::id::AgentId,
    ) -> Result<(), NotLive> {
        let ctl = self.ctl(project).ok_or(NotLive)?;
        let (ack, done) = oneshot::channel();
        ctl.send(project::Ctl::Interrupt {
            agent,
            task: None,
            ack,
        })
        .map_err(|_| NotLive)?;
        match done.await {
            Ok(true) => Ok(()),
            _ => Err(NotLive),
        }
    }

    pub async fn leases_running(&self, project: ProjectId) -> Option<usize> {
        let ctl = self.ctl(project)?;
        let (ack, done) = oneshot::channel();
        ctl.send(project::Ctl::Running(ack)).ok()?;
        done.await.ok()
    }

    pub async fn turns_in_flight(&self) -> usize {
        let ctls: Vec<_> = self
            .projects
            .lock()
            .expect("projects lock")
            .values()
            .map(|p| p.ctl.clone())
            .collect();
        let mut asked = Vec::new();
        for ctl in ctls {
            let (ack, done) = oneshot::channel();
            if ctl.send(project::Ctl::InFlight(ack)).is_ok() {
                asked.push(done);
            }
        }
        let mut turns = 0;
        for done in asked {
            turns += done.await.unwrap_or(0);
        }
        turns
    }

    pub async fn hold_turns(&self, held: bool) -> usize {
        self.shared.turns_held.store(held, Ordering::SeqCst);
        self.turns_in_flight().await
    }

    pub async fn drain(&self) -> usize {
        self.shared.draining.store(true, Ordering::SeqCst);
        self.hold_turns(true).await
    }

    pub async fn resize_terminal(
        &self,
        project: ProjectId,
        lease: Lease,
        size: Size,
    ) -> Result<(), NotLive> {
        let ctl = self.ctl(project).ok_or(NotLive)?;
        let (ack, done) = oneshot::channel();
        ctl.send(project::Ctl::Resize { lease, size, ack })
            .map_err(|_| NotLive)?;
        match done.await {
            Ok(true) => Ok(()),
            _ => Err(NotLive),
        }
    }

    pub fn reconsider(&self) {
        self.shared.fleet.changed();
    }

    pub async fn retry_blocked(&self) {
        let shared = Arc::clone(&self.shared);
        blocking(move || route::retry_blocked(&shared)).await;
    }

    pub fn set_harnesses(
        &self,
        harnesses: HashMap<HarnessId, Arc<dyn Harness>>,
        programs: Vec<std::path::PathBuf>,
    ) {
        *self.shared.harnesses.write().expect("harnesses lock") = harnesses;
        self.shared.sandboxes.set_programs(programs);
        self.reconsider();
    }

    pub fn no_sandbox(&self) -> Option<String> {
        self.shared.sandboxes.backend().err()
    }

    pub fn set_backend(&self, backend: Result<Arc<dyn x100_sandbox::Backend>, String>) {
        self.shared.sandboxes.set_backend(backend);
    }

    pub fn set_toolchain(&self, toolchain: x100_sandbox::Toolchain) {
        self.shared.sandboxes.set_toolchain(toolchain);
    }

    pub async fn change_setting(
        &self,
        project: ProjectId,
        store: ProjectStore,
        change: x100_core::project::SettingChange,
    ) -> Result<(), Refused> {
        let ctx = self.ctx(project).ok();
        let event = vec![(
            Actor::Builder,
            x100_core::event::ProjectEvent::SettingChanged(change),
        )];
        blocking(move || match ctx {
            Some(ctx) => ctx.writer().append(event).map(drop),
            None => store.log.append_all(event).map(drop),
        })
        .await?;
        Ok(())
    }

    pub async fn pause(&self, project: ProjectId) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || ctx.commit(|s, _| split(control::pause(s)))?).await
    }

    pub async fn resume(&self, project: ProjectId) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || ctx.commit(|s, _| split(control::resume(s)))?).await
    }

    pub async fn stop(
        &self,
        project: ProjectId,
        target: x100_core::control::StopTarget,
    ) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        let stop = blocking(move || {
            ctx.commit(|s, clock| match control::stop(s, clock, target) {
                Ok((stop, events)) => (events, Ok(stop)),
                Err(e) => (Vec::new(), Err(e)),
            })?
        })
        .await?;
        self.halt(project, Some(stop.agents)).await;
        Ok(())
    }

    pub async fn start_again(
        &self,
        project: ProjectId,
        target: x100_core::control::StopTarget,
    ) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || ctx.commit(|s, _| split(control::start_again(s, target)))?).await
    }

    pub async fn stop_everything(&self) {
        let projects: Vec<ProjectId> = self
            .projects
            .lock()
            .expect("projects lock")
            .keys()
            .copied()
            .collect();
        for project in &projects {
            if let Ok(ctx) = self.ctx(*project) {
                let paused = blocking(move || {
                    ctx.commit(|s, _| match control::pause(s) {
                        Ok(events) => (events, ()),
                        Err(_) => (Vec::new(), ()),
                    })
                })
                .await;
                if let Err(e) = paused {
                    eprintln!("x100: project {project} could not be paused: {e}");
                }
            }
        }
        let mut ending = Vec::new();
        for project in projects {
            let Some(ctl) = self.ctl(project) else {
                continue;
            };
            let (ack, done) = oneshot::channel();
            if ctl.send(project::Ctl::Halt { agents: None, ack }).is_ok() {
                ending.push(done);
            }
        }
        for done in ending {
            let _ = done.await;
        }
    }

    async fn halt(&self, project: ProjectId, agents: Option<Vec<AgentId>>) {
        let Some(ctl) = self.ctl(project) else {
            return;
        };
        let (ack, done) = oneshot::channel();
        if ctl.send(project::Ctl::Halt { agents, ack }).is_ok() {
            let _ = done.await;
        }
    }

    pub async fn decide(
        &self,
        project: ProjectId,
        action: ActionId,
        decision: Decision,
    ) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        let shared = Arc::clone(&self.shared);
        let remote = ctx.store.log.with_state(|s| s.remote_run(action).is_some());
        let _changing = match remote {
            true => Some(self.shared.machines.changing.lock().await),
            false => None,
        };
        blocking(move || decide::decide(&shared, &ctx, action, decision)).await
    }

    pub async fn daemon_job_fired(&self, job: Job<DaemonJob>) {
        let shared = Arc::clone(&self.shared);
        blocking(move || {
            let now = shared.clock.now();
            let over = shared.daemon.with_state(|d| match &job.does {
                DaemonJob::EndCoolOff(_) => x100_router::cool_off_over(d, &job),
                DaemonJob::ResetWindow { .. } => x100_router::window_reset(d, &job, now),
            });
            if let Some(event) = over
                && let Err(e) = shared.daemon.append(Actor::Daemon, event)
            {
                eprintln!("x100: the end of a cool-off or a window could not be recorded: {e}");
            }
        })
        .await;
        self.reconsider();
    }

    pub fn machine(&self) -> MachineId {
        self.shared.machine
    }

    pub fn room(&self) -> (Option<x100_core::capacity::Room>, u32) {
        (
            (self.shared.room)(),
            self.shared.fleet.live_on(self.shared.machine),
        )
    }

    pub async fn run_after_merge(
        &self,
        project: ProjectId,
    ) -> Result<x100_core::git::CommitId, Refused> {
        self.ctx(project)?;
        let ctl = self
            .ctl(project)
            .ok_or_else(|| Refused::WrongState("the project is not running".into()))?;
        let (ack, done) = oneshot::channel();
        ctl.send(project::Ctl::RunAfterMerge(ack))
            .map_err(|_| Refused::WrongState("the project is not running".into()))?;
        done.await
            .map_err(|_| Refused::WrongState("the project stopped".into()))?
            .map_err(Refused::WrongState)
    }

    pub async fn start_preview(&self, project: ProjectId) -> Result<String, PreviewError> {
        let ctx = self.ctx(project).map_err(|e| match e {
            Refused::NotFound(m) => PreviewError::NotFound(m),
            Refused::WrongState(m) => PreviewError::WrongState(m),
            Refused::Rejected(m) => PreviewError::WrongState(m),
            Refused::Store(s) => PreviewError::Store(s),
        })?;
        let name = x100_core::process::ProcessName(PREVIEW_PROCESS.to_owned());
        let (lead, code_dir, cmd, had_preview) = ctx.store.log.with_state(|s| {
            let Some(p) = s.project() else {
                return Err(PreviewError::WrongState("project is not created".into()));
            };
            let Some(code_dir) = p.code_dir.clone() else {
                return Err(PreviewError::WrongState(
                    "this project has no code directory yet".into(),
                ));
            };
            let Some(cmd) = p.preview_command.clone() else {
                return Err(PreviewError::WrongState(
                    "no preview command is recorded for this project yet".into(),
                ));
            };
            let had_preview = s
                .agent(p.lead)
                .is_some_and(|a| a.processes.contains_key(&name));
            Ok((p.lead, code_dir, cmd, had_preview))
        })?;

        let _ = self.shared.sandboxes.stop_project_preview(project).await;
        if had_preview {
            let c = Arc::clone(&ctx);
            let n = name.clone();
            let _ = blocking(move || {
                c.commit(|state, _| {
                    if state
                        .agent(lead)
                        .is_some_and(|a| a.processes.contains_key(&n))
                    {
                        (
                            vec![(
                                Actor::Builder,
                                x100_core::event::ProjectEvent::ProcessStopped {
                                    agent: lead,
                                    name: n.clone(),
                                    end: x100_core::process::ProcessEnd::Stopped,
                                },
                            )],
                            (),
                        )
                    } else {
                        (Vec::new(), ())
                    }
                })
            })
            .await;
        }

        let settings = (self.shared.settings)();
        let shown = ctx.sandbox_mounts();
        let vars: Vec<(String, String)> = ctx.sandbox_setup().vars().collect();
        let mut started = self
            .shared
            .sandboxes
            .start_project_preview(
                &settings,
                project,
                lead,
                &code_dir,
                &cmd.command,
                cmd.port,
                &shown,
                vars,
            )
            .await
            .map_err(PreviewError::Unavailable)?;

        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if preview_ready(started.exposed.address).await {
                break;
            }
            match started.exit.try_recv() {
                Ok(code) => {
                    let _ = self
                        .shared
                        .sandboxes
                        .preview_exited(project, started.id)
                        .await;
                    let tail = preview_log_tail(&started.log);
                    let why = match code {
                        Some(c) => format!("exited with status {c}"),
                        None => "exited before listening".into(),
                    };
                    let msg = if tail.is_empty() {
                        format!("preview `{}` {why}", cmd.command)
                    } else {
                        format!("preview `{}` {why}: {tail}", cmd.command)
                    };
                    return Err(PreviewError::Unavailable(msg));
                }
                Err(oneshot::error::TryRecvError::Closed) => {
                    let _ = self
                        .shared
                        .sandboxes
                        .preview_exited(project, started.id)
                        .await;
                    return Err(PreviewError::Unavailable(format!(
                        "preview `{}` stopped before listening",
                        cmd.command
                    )));
                }
                Err(oneshot::error::TryRecvError::Empty) => {}
            }
            if tokio::time::Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }

        let url = started.exposed.url();
        let exposed = started.exposed;
        let command = cmd.command.clone();
        let c = Arc::clone(&ctx);
        let n = name.clone();
        let u = url.clone();
        blocking(move || {
            c.writer().append(vec![
                (
                    Actor::Builder,
                    x100_core::event::ProjectEvent::ProcessStarted(x100_core::process::Process {
                        agent: lead,
                        name: n.clone(),
                        command,
                    }),
                ),
                (
                    Actor::Builder,
                    x100_core::event::ProjectEvent::PortExposed {
                        agent: lead,
                        name: n,
                        exposed,
                    },
                ),
                (
                    Actor::Builder,
                    x100_core::event::ProjectEvent::PreviewSet { url: u },
                ),
            ])
        })
        .await
        .map_err(PreviewError::Store)?;

        let sandboxes = Arc::clone(&self.shared.sandboxes);
        let c = Arc::clone(&ctx);
        let preview_id = started.id;
        tokio::spawn(async move {
            let code = started.exit.await.ok().flatten();
            if !sandboxes.preview_exited(project, preview_id).await {
                return;
            }
            let _ = blocking(move || {
                c.commit(|state, _| {
                    if state
                        .agent(lead)
                        .is_some_and(|a| a.processes.contains_key(&name))
                    {
                        (
                            vec![(
                                Actor::Daemon,
                                x100_core::event::ProjectEvent::ProcessStopped {
                                    agent: lead,
                                    name: name.clone(),
                                    end: x100_core::process::ProcessEnd::Exited { code },
                                },
                            )],
                            (),
                        )
                    } else {
                        (Vec::new(), ())
                    }
                })
            })
            .await;
        });

        Ok(url)
    }

    pub async fn stop_preview(&self, project: ProjectId) -> Result<(), PreviewError> {
        let ctx = self.ctx(project).map_err(|e| match e {
            Refused::NotFound(m) => PreviewError::NotFound(m),
            Refused::WrongState(m) => PreviewError::WrongState(m),
            Refused::Rejected(m) => PreviewError::WrongState(m),
            Refused::Store(s) => PreviewError::Store(s),
        })?;
        let _ = self.shared.sandboxes.stop_project_preview(project).await;
        let lead = ctx
            .store
            .log
            .with_state(|s| s.project().map(|p| p.lead))
            .ok_or_else(|| PreviewError::WrongState("project is not created".into()))?;
        let name = x100_core::process::ProcessName(PREVIEW_PROCESS.to_owned());
        let c = Arc::clone(&ctx);
        blocking(move || {
            c.commit(|state, _| {
                if state
                    .agent(lead)
                    .is_some_and(|a| a.processes.contains_key(&name))
                {
                    (
                        vec![(
                            Actor::Builder,
                            x100_core::event::ProjectEvent::ProcessStopped {
                                agent: lead,
                                name: name.clone(),
                                end: x100_core::process::ProcessEnd::Stopped,
                            },
                        )],
                        (),
                    )
                } else {
                    (Vec::new(), ())
                }
            })
        })
        .await
        .map_err(PreviewError::Store)?;
        Ok(())
    }

    pub async fn detach_project(&self, project: ProjectId) {
        let _ = self.shared.sandboxes.stop_project_preview(project).await;
        let handle = self
            .projects
            .lock()
            .expect("projects lock")
            .remove(&project);
        if let Some(p) = handle {
            let (ack, done) = oneshot::channel();
            if p.ctl.send(project::Ctl::Shutdown(ack)).is_ok() {
                let _ = done.await;
            }
            let _ = p.task.await;
            self.end_remote_runs(project, "the project was closed")
                .await;
            let _ = self.shared.sandboxes.destroy_project(p.ctx.id).await;
        }
        self.shared.fleet.forget(project);
    }

    async fn end_remote_runs(&self, project: ProjectId, why: &str) {
        self.shared.machines.runs.end_all(project, why).await;
    }

    pub async fn shutdown(&self) {
        let handles: Vec<_> = self
            .projects
            .lock()
            .expect("projects lock")
            .drain()
            .map(|(_, p)| p)
            .collect();
        for p in handles {
            let ctx = Arc::clone(&p.ctx);
            let left_running =
                blocking(move || ctx.store.log.with_state(recover::left_running)).await;
            let (ack, done) = oneshot::channel();
            if p.ctl.send(project::Ctl::Shutdown(ack)).is_ok() {
                let _ = done.await;
            }
            let _ = p.task.await;
            self.end_remote_runs(p.ctx.id, "x100 stopped").await;
            let ctx = Arc::clone(&p.ctx);
            let mut had = blocking(move || ctx.store.log.with_state(with_processes)).await;
            had.extend(left_running);
            let ended = self.shared.sandboxes.destroy_project(p.ctx.id).await;
            processes_ended(&p.ctx, ended).await;
            told_of_stopped_processes(&p.ctx, had).await;
        }
        self.shared.sandboxes.remove_builds();
    }
}

fn preview_log_tail(path: &std::path::Path) -> String {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let Ok(mut file) = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW)
        .open(path)
    else {
        return String::new();
    };
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return String::new();
    }
    let mut text = String::new();
    if file.read_to_string(&mut text).is_err() {
        return String::new();
    }
    let trimmed = text.trim();
    if trimmed.len() <= 400 {
        return trimmed.to_owned();
    }
    let mut start = trimmed.len() - 400;
    while !trimmed.is_char_boundary(start) {
        start += 1;
    }
    trimmed[start..].trim().to_owned()
}

async fn preview_ready(addr: std::net::SocketAddr) -> bool {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let Ok(Ok(mut stream)) = tokio::time::timeout(
        std::time::Duration::from_millis(300),
        tokio::net::TcpStream::connect(addr),
    )
    .await
    else {
        return false;
    };
    if stream
        .write_all(b"HEAD / HTTP/1.0\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .is_err()
    {
        return false;
    }
    let mut buf = [0u8; 16];
    matches!(
        tokio::time::timeout(
            std::time::Duration::from_millis(500),
            stream.read(&mut buf),
        )
        .await,
        Ok(Ok(n)) if n > 0
    )
}
