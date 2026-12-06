//! Agents at work as an organisation: the CEO, leads and workers, delegation down the tree and
//! reports back up, the inbox, waits, jobs, and the start pack every driver starts from.
//!
//! - Each project has a turn loop ([`project`]) that gives an agent's waiting inbox items to its
//!   warm driver, or starts one, and a driver task per driver ([`driver`]) that records its turns.
//! - Agents act through the daemon's tools, which arrive at the [`Desk`] whatever carries them:
//!   MCP for the real harnesses ([`ToolServer`]), a callback for the fake one.
//!   [`tools`] decides each call from the folded state alone; the desk records it as an action,
//!   does the git work it needs, and appends what happened.
//! - Every append goes through one writer per project, which closes the waits its events end
//!   ([`settle`]), so the rule in `Wait::ended_by` has one home.
//!
//! - Every turn, a further turn on a warm driver included, runs on what the router in
//!   `x100-router` decides ([`route`]), with the room drivers take on the machine and on logins
//!   counted across every project ([`fleet`]).
//!
//! - Every driver runs in its agent's sandbox, reaching the outside only through its own route on
//!   the vault's proxy ([`sandbox`]), and everything a driver emits is redacted of credential
//!   values before it is recorded.
//!
//! - Every tool call, merge, request out through the proxy and command a permission hook stops
//!   is an action the gate of `x100-gate` allows or holds for the builder ([`gate`], [`admit`]),
//!   with the connected decision model asked about what no rule covers ([`classify`]), and the
//!   builder's decision is carried out and told to the agent ([`decide`]).

mod access;
mod admit;
mod after_merge;
mod branches;
mod builder;
mod builder_issues;
mod buildout;
mod check;
mod comments;
mod control;
mod ctx;
mod decide;
mod desk;
mod driver;
mod egress;
mod environment_http;
mod eval;
mod evidence;
mod fleet;
mod gate;
mod ids;
mod integrate;
mod jobs;
mod mcp;
mod merging;
mod oneoff;
pub mod pack;
mod processes;
mod project;
mod rate;
mod recall;
mod recover;
mod redact;
mod reflect;
mod retry;
mod room;
mod rounds;
mod route;
mod sandbox;
mod settle;
mod shelf;
mod spec;
mod steer;
mod store;
mod tools;
mod tree;
mod triage;
mod turns;
mod watchdog;
mod workdir;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use tokio::sync::{mpsc, oneshot};
use x100_core::action::Decision;
use x100_core::dice::Dice;
use x100_core::effort::EffortRange;
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::id::{
    ActionId, AgentId, DriverId, FileId, HarnessId, JobId, MachineId, MessageId, ProjectId, TaskId,
};
use x100_core::job::{DaemonJob, Job, ProjectJob};
use x100_core::money::Money;
use x100_core::party::Actor;
use x100_core::settings::DaemonSettings;
use x100_core::time::{Clock, Timestamp};
use x100_core::wait::Wait;
use x100_drivers::Harness;
use x100_drivers::terminal::Size;
use x100_jobs::Scheduler;
use x100_router::Installed;
use x100_store::{DaemonLog, ProjectStore};

pub use access::Private;
pub use builder::{BuilderVerdict, Refused, Sent};
pub use desk::hold::HOLD as WAIT_HOLD;
pub use desk::{Desk, Refusal};
pub use egress::EgressEnd;
pub use ids::{OsDice, new_id};
pub use mcp::ToolServer;
pub use processes::{ProcessRegistry, Reaped};
pub use recover::recover;
pub use room::{RoomProbe, measure_room};
pub use sandbox::{Containment, ensure_slots};

use ctx::ProjectCtx;
use store::blocking;
use x100_vault::Redactor;

/// Records that each agent's processes ended with its sandbox.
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

/// A decision that is all or nothing: the events to append, or why none are.
fn split(decided: Result<ctx::Events, Refused>) -> (ctx::Events, Result<(), Refused>) {
    match decided {
        Ok(events) => (events, Ok(())),
        Err(e) => (Vec::new(), Err(e)),
    }
}

/// The daemon's settings as they are now, read whenever one is needed so a change reaches the
/// next decision.
pub type Settings = Arc<dyn Fn() -> DaemonSettings + Send + Sync>;

/// Everything the orchestrator is built from.
pub struct Config {
    pub clock: Arc<dyn Clock>,
    /// What a new agent's look is rolled with: [`OsDice`], or a seeded one for a run that must
    /// repeat.
    pub dice: Arc<dyn Dice>,
    /// The harnesses this run can start, by the id the daemon's log gives each.
    pub harnesses: HashMap<HarnessId, Arc<dyn Harness>>,
    /// The machine those harnesses run on.
    pub machine: MachineId,
    /// The daemon's log: harnesses, machines, cool-offs and settings, which the router reads and
    /// a cool-off is written to.
    pub daemon: DaemonLog,
    /// The daemon log's job clock, told of each cool-off's end.
    pub daemon_jobs: Scheduler<DaemonState>,
    pub settings: Settings,
    /// Where each driver's process is written down, so a killed daemon's drivers can be found.
    pub processes: Arc<ProcessRegistry>,
    /// Where drivers' tool calls arrive. The harnesses are given it too, so it is made first.
    pub desk: Arc<Desk>,
    pub containment: Containment,
    /// Replaces every credential value it knows in what drivers emit, before it is recorded.
    pub redactor: Redactor,
    /// One turn at a time in each project, the agent whose oldest waiting item came first going
    /// next. Agents' processes run concurrently, so only this makes a log made on the fake
    /// harness the same on every run. The daemon runs turns side by side.
    pub serial: bool,
    /// The machine's free memory and disk, read before a driver starts: [`measure_room`], or a
    /// stand-in in tests.
    pub room: RoomProbe,
    /// How often an agent waiting for memory or disk is tried again. Room can free by itself,
    /// as another program on the machine ends, so the end of a driver is not the only cue.
    pub room_recheck: std::time::Duration,
    /// How long a `wait` is held open in the turn: [`WAIT_HOLD`], or shorter in tests.
    pub wait_hold: std::time::Duration,
    /// The daemon's data directory, where its socket is, which an after-merge command run on the
    /// host is told so it can use x100's command line.
    pub data_dir: std::path::PathBuf,
}

pub(crate) struct Shared {
    pub clock: Arc<dyn Clock>,
    pub dice: Arc<dyn Dice>,
    /// Replaced whole when the builder asks for a rescan.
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
    /// Requests out the gate let go whose report must do more than end an action already
    /// recorded: one using an approval, and one recorded only once it has ended.
    pub in_flight: Mutex<HashMap<ActionId, admit::LetOut>>,
    /// Held while a harness's block is read and a change to it recorded, so drivers ending at
    /// once record one block, or one unblock, between them.
    pub blocks: Mutex<()>,
    /// The checks that may run at once on this machine, across its projects.
    pub checks: tokio::sync::Semaphore,
    /// Held while idle agents' build output is removed for want of disk, so two projects' loops
    /// do not both remove for the same shortage.
    pub cleaning: tokio::sync::Mutex<()>,
    /// The daemon moves onto a new build: no project's loop starts a turn while this is set.
    pub turns_held: AtomicBool,
    /// The daemon drains to move onto a new build: a held `wait` ends its turn, and no `wait` is
    /// held from now on.
    pub draining: AtomicBool,
}

impl Shared {
    pub fn harness(&self, id: HarnessId) -> Option<Arc<dyn Harness>> {
        self.harnesses
            .read()
            .expect("harnesses lock")
            .get(&id)
            .cloned()
    }

    /// What this daemon can start now.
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

/// Name used for a project's daemon-managed preview server process on the CEO agent.
pub(crate) const PREVIEW_PROCESS: &str = "x100-preview";

/// Why a project's preview server could not be started or stopped.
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

/// Why a request for one driver, to stop it or to resize its terminal, was not carried out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DriverError {
    #[error("no such driver")]
    NotFound,
    #[error("the driver has already ended")]
    NotLive,
}

struct ProjectHandle {
    ctx: Arc<ProjectCtx>,
    ctl: mpsc::UnboundedSender<project::Ctl>,
    task: tokio::task::JoinHandle<()>,
}

/// Runs the turn loop of every attached project. Clones share it.
#[derive(Clone)]
pub struct Orchestrator {
    shared: Arc<Shared>,
    projects: Arc<Mutex<HashMap<ProjectId, ProjectHandle>>>,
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
        let made = Self {
            shared: Arc::new(Shared {
                fleet: fleet::Fleet::new(Arc::clone(&config.clock)),
                clock: config.clock,
                dice: config.dice,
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
                in_flight: Mutex::new(HashMap::new()),
                blocks: Mutex::new(()),
                checks: tokio::sync::Semaphore::new(check::AT_ONCE),
                cleaning: tokio::sync::Mutex::new(()),
                turns_held: AtomicBool::new(false),
                draining: AtomicBool::new(false),
            }),
            projects: Arc::new(Mutex::new(HashMap::new())),
        };
        desk.attach_shared(Arc::downgrade(&made.shared));
        made
    }

    /// Starts the turn loop of a project whose store is open. Any driver the log shows as live
    /// must have been dealt with by [`recover`] first. An agent that already has inbox items gets
    /// a driver at once. `jobs` is the scheduler that fires the project's jobs, told of each job
    /// the orchestrator appends.
    pub fn attach(&self, project: ProjectId, store: ProjectStore, jobs: Scheduler<ProjectState>) {
        let ctx = ProjectCtx::new(
            project,
            store,
            self.shared.data_dir.clone(),
            Arc::clone(&self.shared.clock),
            Arc::clone(&self.shared.dice),
            Arc::clone(&self.shared.settings),
            jobs,
        );
        let (ctl, task) = project::spawn(Arc::clone(&self.shared), Arc::clone(&ctx));
        let _ = ctx.ctl.set(ctl.downgrade());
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

    /// The builder's message to the chief, which opens no task: the chief decides whether it is
    /// answered in the chat, joins work under way, or opens new work.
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

    /// Like [`Self::send_chat`], with the builder's pick in the chat for the chief: `None` leaves
    /// the project's pick as it is, and a pick with neither model nor effort sets it back to
    /// Auto. A pick that changes it is recorded in the same append as the message.
    pub async fn send_chat_with(
        &self,
        project: ProjectId,
        body: String,
        attachments: Vec<FileId>,
        in_reply_to: Option<MessageId>,
        pick: Option<x100_core::message::ChatPick>,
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
            )
        })
        .await
    }

    /// The builder takes back a path given to the project's agents: every driver of the project
    /// ends, and every sandbox that shows it goes, before the agents' next turns.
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

    /// The builder renames a project.
    pub async fn rename(&self, project: ProjectId, name: String) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || builder::rename(&ctx, name)).await
    }

    /// The builder comments on a spec item, a task or a file (evidence files share their task's
    /// thread), and its owner is woken to act on it; or on a line of a task's merge, and the agent
    /// that wrote the line is woken.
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

    /// Like [`Self::comment`], creating and linking `evidence` items to the comment atomically.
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

    /// The diff of a task's merge made ready, one page of it, from the project's repository.
    pub async fn merge_diff(
        &self,
        project: ProjectId,
        task: TaskId,
        page: usize,
    ) -> Result<x100_core::review::MergeDiff, Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || builder::merge_diff(&ctx, task, page)).await
    }

    /// The builder sends a task's merge back with a note, and the comments on its lines go with
    /// it to the agents that wrote them.
    pub async fn send_back(
        &self,
        project: ProjectId,
        task: TaskId,
        note: String,
    ) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || builder::send_back(&ctx, task, note)).await
    }

    /// The builder sets or changes a task's size, with the reason its timeline shows.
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

    /// The builder approves or cancels a report that waits on its review, such as the chief's
    /// report on the builder's own task. An approved one lands what it holds.
    pub async fn review(
        &self,
        project: ProjectId,
        task: TaskId,
        verdict: builder::BuilderVerdict,
    ) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        let c = Arc::clone(&ctx);
        let lands = blocking(move || builder::review(&c, task, verdict)).await?;
        if lands {
            check::drive(Arc::clone(&self.shared), ctx, task).await;
        }
        Ok(())
    }

    /// The builder runs a check that could not run once more.
    pub async fn check_again(&self, project: ProjectId, task: TaskId) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        let c = Arc::clone(&ctx);
        blocking(move || builder::check_again(&c, task)).await?;
        check::drive(Arc::clone(&self.shared), ctx, task).await;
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
        blocking(move || shelf::skills(&data_dir, project_dir.as_deref(), scope)).await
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
        blocking(move || shelf::read_skill(&data_dir, project_dir.as_deref(), scope, &name)).await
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

    /// Reflect now: the builder gives the CEO a reflection task over the work since the last
    /// one. Returns the task.
    pub async fn reflect(&self, project: ProjectId) -> Result<TaskId, Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || reflect::reflect(&ctx)).await
    }

    /// The builder sets the project's objective, changes it, or clears it with `None`. Setting it
    /// opens a round if none is going, and gives the chief a task for it.
    pub async fn set_objective(
        &self,
        project: ProjectId,
        objective: Option<x100_core::objective::Objective>,
    ) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || rounds::set(&ctx, objective)).await
    }

    /// The builder reverts the change to the team made at event `change`.
    pub async fn revert_team_change(
        &self,
        project: ProjectId,
        change: x100_core::event::Seq,
    ) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || builder::revert_team_change(&ctx, change)).await
    }

    /// The builder cancels a job. Any wait on it ends.
    pub async fn cancel_job(&self, project: ProjectId, job: JobId) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || builder::cancel_job(&ctx, job)).await
    }

    /// A job the project's clock has fired: its `Fired` event is in the log, and this acts on
    /// it. Returns once the reaction is in the log.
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

    /// What the agent is waiting for, each with its deadline.
    pub fn waits(&self, project: ProjectId, agent: AgentId) -> Option<Vec<Wait>> {
        let ctx = self.ctx(project).ok()?;
        ctx.store
            .log
            .with_state(|s| s.agent(agent).map(|a| a.waits.values().cloned().collect()))
    }

    /// The start pack a driver was given, from its agent's transcript. Blocks on the store.
    pub fn start_pack(&self, project: ProjectId, driver: DriverId) -> Option<String> {
        let ctx = self.ctx(project).ok()?;
        pack::recorded(&ctx.store, driver)
    }

    /// Replaces the driver acting for `agent`, as the builder asks from the agent's view: it is
    /// stopped as [`Orchestrator::stop_driver`] stops one, and the agent's next driver takes its
    /// work over. Returns the driver it replaced, once that driver's process is gone.
    pub async fn replace_driver(
        &self,
        project: ProjectId,
        agent: AgentId,
    ) -> Result<DriverId, DriverError> {
        let ctx = self.ctx(project).map_err(|_| DriverError::NotFound)?;
        let acting = ctx.store.log.with_state(|s| {
            s.agent(agent)
                .map(|_| s.acting_driver(agent))
                .ok_or(DriverError::NotFound)
        })?;
        let driver = acting.ok_or(DriverError::NotLive)?;
        self.stop_driver(project, driver).await?;
        Ok(driver)
    }

    /// Stops `agent`'s running turn now, as the builder asks, keeping its driver. What the turn was
    /// given waits for its next. `WrongState` when no turn of the agent's is running.
    pub async fn interrupt_turn(
        &self,
        project: ProjectId,
        agent: x100_core::id::AgentId,
    ) -> Result<(), DriverError> {
        let ctl = self.ctl(project).ok_or(DriverError::NotFound)?;
        let (ack, done) = oneshot::channel();
        ctl.send(project::Ctl::Interrupt {
            agent,
            task: None,
            ack,
        })
        .map_err(|_| DriverError::NotLive)?;
        match done.await {
            Ok(true) => Ok(()),
            _ => Err(DriverError::NotLive),
        }
    }

    /// How many of the project's driver tasks the turn loop has not yet seen end, asked of the loop
    /// itself, so the answer follows everything it has handled. Tests read it to know a loop is
    /// done with its drivers without waiting on the clock. `None` when the project is not attached.
    pub async fn drivers_running(&self, project: ProjectId) -> Option<usize> {
        let ctl = self.ctl(project)?;
        let (ack, done) = oneshot::channel();
        ctl.send(project::Ctl::Running(ack)).ok()?;
        done.await.ok()
    }

    /// How many turns and compactions run now in every project, asked of each loop, so a loop
    /// mid-way through starting one answers once it has. While [`Orchestrator::hold_turns`]
    /// holds them, no loop starts another after it has answered.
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

    /// Holds every project's turns, or lets them start again, and answers how many run now. A loop
    /// that passed over a turn while held decides it again as it answers.
    pub async fn hold_turns(&self, held: bool) -> usize {
        self.shared.turns_held.store(held, Ordering::SeqCst);
        self.turns_in_flight().await
    }

    /// The daemon drains to move onto a new build: turns stay held for good, and every held
    /// `wait` ends its turn. Answers how many turns run now.
    pub async fn drain(&self) -> usize {
        self.shared.draining.store(true, Ordering::SeqCst);
        self.hold_turns(true).await
    }

    /// Stops a driver the builder chose, and records it. Whatever turn it was in is lost and its
    /// inbox items go to the next driver. Returns once the driver's process is gone.
    pub async fn stop_driver(
        &self,
        project: ProjectId,
        driver: DriverId,
    ) -> Result<(), DriverError> {
        let ctl = self.ctl(project).ok_or(DriverError::NotFound)?;
        let (ack, done) = oneshot::channel();
        ctl.send(project::Ctl::Stop { driver, ack })
            .map_err(|_| DriverError::NotLive)?;
        match done.await {
            Ok(true) => Ok(()),
            _ => Err(DriverError::NotLive),
        }
    }

    /// A viewer's pane, in cells, for a live driver's terminal: its program redraws at that size,
    /// and the resize is recorded among its chunks. Returns once the terminal has been told.
    pub async fn resize_terminal(
        &self,
        project: ProjectId,
        driver: DriverId,
        size: Size,
    ) -> Result<(), DriverError> {
        let ctl = self.ctl(project).ok_or(DriverError::NotFound)?;
        let (ack, done) = oneshot::channel();
        ctl.send(project::Ctl::Resize { driver, size, ack })
            .map_err(|_| DriverError::NotLive)?;
        match done.await {
            Ok(true) => Ok(()),
            _ => Err(DriverError::NotLive),
        }
    }

    /// The builder sets a lead's budget. Refused if the leads' budgets would pass the project's
    /// total. The next decision for any of the lead's agents reads it.
    pub async fn set_budget(
        &self,
        project: ProjectId,
        lead: AgentId,
        budget: Money,
    ) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || builder::set_budget(&ctx, lead, budget)).await
    }

    /// The builder sets an agent's effort range. A warm driver outside it is replaced at the
    /// agent's next turn.
    pub async fn set_effort(
        &self,
        project: ProjectId,
        agent: AgentId,
        range: EffortRange,
    ) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || builder::set_effort(&ctx, agent, range)).await
    }

    /// The builder changes how an agent looks.
    pub async fn set_appearance(
        &self,
        project: ProjectId,
        agent: AgentId,
        look: x100_core::appearance::Appearance,
    ) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || builder::set_appearance(&ctx, agent, look)).await
    }

    /// Something in the daemon's log changed that could let an agent waiting for a driver find
    /// one: a machine's cap, a rescan of the harnesses. Every project tries its waiting agents
    /// again.
    pub fn reconsider(&self) {
        self.shared.fleet.changed();
    }

    /// The daemon's tries of blocked harnesses: lets each try that fell due start, and tells the
    /// builder of a refused key that outlasted them. The daemon calls it every few seconds on the
    /// real clock, and after it moves the fake one.
    pub async fn retry_blocked(&self) {
        let shared = Arc::clone(&self.shared);
        blocking(move || route::retry_blocked(&shared)).await;
    }

    /// The harnesses this run can start, and the programs a sandbox shows for them, after a
    /// rescan found them again.
    pub fn set_harnesses(
        &self,
        harnesses: HashMap<HarnessId, Arc<dyn Harness>>,
        programs: Vec<std::path::PathBuf>,
    ) {
        *self.shared.harnesses.write().expect("harnesses lock") = harnesses;
        self.shared.sandboxes.set_programs(programs);
        self.reconsider();
    }

    /// The shared Node and Playwright sandboxes made from now on are given, once the daemon has
    /// its Playwright ready.
    pub fn set_toolchain(&self, toolchain: x100_sandbox::Toolchain) {
        self.shared.sandboxes.set_toolchain(toolchain);
    }

    /// The builder pauses the project: no turn starts and no driver is started until it is
    /// resumed. A turn already running is left to end, so nothing it was doing is lost.
    pub async fn pause(&self, project: ProjectId) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || ctx.commit(|s, _| split(control::pause(s)))?).await
    }

    /// The builder resumes a paused project. The same agents carry on with the same tasks, the
    /// queued first in their order, and the deadlines the pause held move later by its length.
    pub async fn resume(&self, project: ProjectId) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || ctx.commit(|s, _| split(control::resume(s)))?).await
    }

    /// The builder stops a task with its whole branch, or an agent with every task it holds.
    /// The stop is recorded first; then every driver working under it ends at once, a turn in
    /// progress with it, and its worktree is checkpointed and left as it is. Returns once those
    /// drivers have ended.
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

    /// The builder starts stopped work again: the same agents carry on with the same tasks, each
    /// on a new driver that takes its work over.
    pub async fn start_again(
        &self,
        project: ProjectId,
        target: x100_core::control::StopTarget,
    ) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || ctx.commit(|s, _| split(control::start_again(s, target)))?).await
    }

    /// The builder stops everything: every project not yet paused is paused, and every driver of
    /// every project ends at once, the turns in progress with them. Resuming a project starts
    /// its work again, each interrupted agent on a new driver that takes its work over.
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
        // Every project is told before any is waited on, so their drivers end side by side.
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

    /// Ends the drivers of `agents` in `project`, or all of them, and returns when they have.
    async fn halt(&self, project: ProjectId, agents: Option<Vec<AgentId>>) {
        let Some(ctl) = self.ctl(project) else {
            return;
        };
        let (ack, done) = oneshot::channel();
        if ctl.send(project::Ctl::Halt { agents, ack }).is_ok() {
            let _ = done.await;
        }
    }

    /// The builder approves or denies a held action. What it calls for is done before this
    /// returns, and the agent is told through its inbox.
    pub async fn decide(
        &self,
        project: ProjectId,
        action: ActionId,
        decision: Decision,
    ) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        let shared = Arc::clone(&self.shared);
        blocking(move || decide::decide(&shared, &ctx, action, decision)).await
    }

    /// A job of the daemon's log fired: a cool-off ends, if that job is still what ends it, or a
    /// usage window resets, if its reset is still due; and agents waiting for a driver try again,
    /// queued ones first by rank. Blocks on the store briefly.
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

    /// The machine this daemon's drivers run on.
    pub fn machine(&self) -> MachineId {
        self.shared.machine
    }

    /// The machine's room as the router sees it now, and how many drivers are live on it.
    pub fn room(&self) -> (Option<x100_core::capacity::Room>, u32) {
        (
            (self.shared.room)(),
            self.shared.fleet.live_on(self.shared.machine),
        )
    }

    /// The builder runs the project's after-merge command now, on main as it is, and gets the
    /// commit it runs for. Refused when the project has no command or a run is under way.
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

    /// Starts or restarts the project's preview server on its main branch using its recorded
    /// preview command and port, and returns the loopback URL where the builder reaches it.
    pub async fn start_preview(&self, project: ProjectId) -> Result<String, PreviewError> {
        let ctx = self.ctx(project).map_err(|e| match e {
            Refused::NotFound(m) => PreviewError::NotFound(m),
            Refused::WrongState(m) => PreviewError::WrongState(m),
            Refused::Rejected(m) => PreviewError::WrongState(m),
            Refused::Store(s) => PreviewError::Store(s),
        })?;
        let name = x100_core::process::ProcessName(PREVIEW_PROCESS.to_owned());
        let (ceo, code_dir, cmd, had_preview) = ctx.store.log.with_state(|s| {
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
                .agent(p.ceo)
                .is_some_and(|a| a.processes.contains_key(&name));
            Ok((p.ceo, code_dir, cmd, had_preview))
        })?;

        let _ = self.shared.sandboxes.stop_project_preview(project).await;
        if had_preview {
            let c = Arc::clone(&ctx);
            let n = name.clone();
            let _ = blocking(move || {
                c.commit(|state, _| {
                    if state
                        .agent(ceo)
                        .is_some_and(|a| a.processes.contains_key(&n))
                    {
                        (
                            vec![(
                                Actor::Builder,
                                x100_core::event::ProjectEvent::ProcessStopped {
                                    agent: ceo,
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
                ceo,
                &code_dir,
                &cmd.command,
                cmd.port,
                &shown,
                vars,
            )
            .await
            .map_err(PreviewError::Unavailable)?;

        // Wait briefly so the server inside the sandbox is actually accepting requests (the
        // sandbox's host-side listener accepts TCP connections immediately and closes them with
        // EOF until the inner port is bound), and catch an immediate crash with its output.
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
                        agent: ceo,
                        name: n.clone(),
                        command,
                    }),
                ),
                (
                    Actor::Builder,
                    x100_core::event::ProjectEvent::PortExposed {
                        agent: ceo,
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
                        .agent(ceo)
                        .is_some_and(|a| a.processes.contains_key(&name))
                    {
                        (
                            vec![(
                                Actor::Daemon,
                                x100_core::event::ProjectEvent::ProcessStopped {
                                    agent: ceo,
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

    /// Stops the project's daemon-managed preview server, if one is running.
    pub async fn stop_preview(&self, project: ProjectId) -> Result<(), PreviewError> {
        let ctx = self.ctx(project).map_err(|e| match e {
            Refused::NotFound(m) => PreviewError::NotFound(m),
            Refused::WrongState(m) => PreviewError::WrongState(m),
            Refused::Rejected(m) => PreviewError::WrongState(m),
            Refused::Store(s) => PreviewError::Store(s),
        })?;
        let _ = self.shared.sandboxes.stop_project_preview(project).await;
        let ceo = ctx
            .store
            .log
            .with_state(|s| s.project().map(|p| p.ceo))
            .ok_or_else(|| PreviewError::WrongState("project is not created".into()))?;
        let name = x100_core::process::ProcessName(PREVIEW_PROCESS.to_owned());
        let c = Arc::clone(&ctx);
        blocking(move || {
            c.commit(|state, _| {
                if state
                    .agent(ceo)
                    .is_some_and(|a| a.processes.contains_key(&name))
                {
                    (
                        vec![(
                            Actor::Builder,
                            x100_core::event::ProjectEvent::ProcessStopped {
                                agent: ceo,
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

    /// Stops and detaches one project (its turn loop, drivers, preview server, and sandboxes)
    /// without shutting down other projects. Used when permanently deleting a project.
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
            let _ = self.shared.sandboxes.destroy_project(p.ctx.id).await;
        }
        // After its loop has stopped, which would otherwise say who its managers are again.
        self.shared.fleet.forget(project);
    }

    /// Stops every driver, recording a warm one as ended and a running one as failed, both
    /// because the daemon stopped, and returns when no driver process of ours is left and every
    /// driver's task, a crashed one's included, has finished, so none is still on record.
    pub async fn shutdown(&self) {
        let handles: Vec<_> = self
            .projects
            .lock()
            .expect("projects lock")
            .drain()
            .map(|(_, p)| p)
            .collect();
        for p in handles {
            let (ack, done) = oneshot::channel();
            if p.ctl.send(project::Ctl::Shutdown(ack)).is_ok() {
                let _ = done.await;
            }
            // The loop returns once it has acknowledged; waiting for it leaves nothing behind.
            let _ = p.task.await;
            let ended = self.shared.sandboxes.destroy_project(p.ctx.id).await;
            processes_ended(&p.ctx, ended).await;
        }
        self.shared.sandboxes.remove_builds();
    }
}

/// The end of a preview's log, read only if it is a file of its own: the preview's command could
/// have left a link there to any file the daemon can read, and this goes back to the agent.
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

/// Checks that a preview server behind `addr` is listening, not merely that a sandbox's host-side
/// forwarder accepted the socket and dropped it with EOF because the inner port is not bound yet.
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
