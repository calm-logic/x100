//! A project on disk with the orchestrator running it in this process: fake-harness child
//! processes playing a script, a real store and git in a temporary directory, the fake clock, and
//! one turn at a time so the log comes out the same on every run.
#![allow(dead_code)]

pub mod mcp;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use x100_core::driver::DriverState;
use x100_core::effort::EffortRange;
use x100_core::event::{DaemonEvent, Envelope, ProjectEvent};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::harness::{HarnessKind, Machine, ModelOffer, Support};
use x100_core::id::{
    AgentId, DriverId, FileId, HarnessId, MachineId, MessageId, ProjectId, TaskId,
};
use x100_core::money::Money;
use x100_core::party::Actor;
use x100_core::project::Settings as ProjectSettings;
use x100_core::settings::{DaemonSetting, DaemonSettings};
use x100_core::time::{Clock, FakeClock, Timestamp};
use x100_drivers::fake::{DaemonTools, FakeHarness};
use x100_drivers::{DriverHandle, DriverSpec, Harness, StartError, ToolEndpoint};
use x100_jobs::Scheduler;
use x100_orch::{Config, Containment, Desk, Orchestrator, ProcessRegistry, ToolServer};
use x100_store::{DaemonLog, ProjectStore};

pub const FAKE: &str = env!("CARGO_BIN_EXE_x100-orch-fake-harness");

/// The scripts name times on this clock, so a run is the same however long it takes.
pub const START: Timestamp = Timestamp::from_millis(1_794_387_600_000);
pub const WAIT: Duration = Duration::from_secs(60);

/// How long a wait that follows what the project is doing lets it go on before calling the run
/// hung. It is not what decides a test.
pub const HUNG: Duration = Duration::from_secs(600);
pub const HOUR: Duration = Duration::from_secs(3600);

pub struct World {
    pub dir: tempfile::TempDir,
    pub clock: FakeClock,
    pub store: ProjectStore,
    pub project: ProjectId,
    pub ceo: AgentId,
    pub orch: Orchestrator,
    pub scheduler: Scheduler<ProjectState>,
    /// The daemon's log, which the router reads and cool-offs are written to, and its job clock.
    pub daemon: DaemonLog,
    pub daemon_jobs: Scheduler<DaemonState>,
    /// Each provider's harness, in the order the setup named its script.
    pub harnesses: Vec<HarnessId>,
    pub desk: Arc<Desk>,
    /// Serving the tools over MCP, when the setup asked for it.
    pub tools: Option<ToolServer>,
    /// Where each driver was told to reach the tools, as its harness was given it.
    pub endpoints: Endpoints,
    /// The machine's room as the router is told it; `None` refuses nothing.
    pub room: Arc<Mutex<Option<x100_core::capacity::Room>>>,
    /// How long each measure of the room takes. Nothing by default; a real machine's takes a
    /// few milliseconds, which is what let a recheck made afresh each loop never come due.
    pub room_takes: Arc<Mutex<Duration>>,
    /// Run once, by the next agent the router judges after it is set, just as the router asks for
    /// the machine's room. A test uses it to move the clock in the middle of a pass.
    pub on_room: OnRoom,
    pub redactor: x100_vault::Redactor,
}

pub type OnRoom = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;

pub type Endpoints = Arc<Mutex<HashMap<DriverId, ToolEndpoint>>>;

/// How the project begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    /// Already set up as Fernleaf, with its code directory, for tests about what comes after.
    SetUp,
    /// New: no name, no intent, no code directory, as the builder's first message finds it.
    New,
    /// New, on the existing folder `existing` in the test's directory, which holds a README.
    Existing,
    /// Set up as Fernleaf by a build from before `initialize_project`: named, with a lead Dev on
    /// its team, and never initialized. The lead is written into the stored log as that build
    /// wrote it, which a new append would refuse.
    BeforeInitialization,
}

/// One script, and more for more providers. Every provider's harness is allowed unless the setup
/// names which, by the number of its script.
pub struct Setup<'a> {
    pub script: &'a str,
    pub providers: &'a [&'a str],
    pub allowed: Option<&'a [usize]>,
    pub budget: Money,
    pub settings: DaemonSettings,
    /// When the chief reflects by itself. Off, as in a log stored before reflection's triggers.
    pub reflection: x100_core::signal::ReflectionSettings,
    /// Serve the tools over MCP as well as in-process.
    pub serve: bool,
    /// The scripts, by number, whose harness the daemon's log puts on a provider login.
    pub logins: &'a [(usize, &'a str)],
    pub start: Start,
    /// Run one turn at a time for deterministic logs (default true). Set false to test
    /// concurrent capacity contention against a busy running driver.
    pub serial: bool,
    /// What the orchestrator cuts from output it records: nothing unless a test gives values.
    pub redactor: x100_vault::Redactor,
}

impl<'a> Setup<'a> {
    pub fn new(script: &'a str) -> Self {
        // Long enough that a test moving the clock a day on expires no wait it did not mean to.
        let settings = DaemonSettings {
            default_wait_deadline: 7 * 24 * HOUR,
            ..DaemonSettings::default()
        };
        Self {
            script,
            providers: &[],
            allowed: None,
            budget: Money::from_dollars(50),
            settings,
            reflection: Default::default(),
            serve: false,
            logins: &[],
            start: Start::SetUp,
            serial: true,
            redactor: x100_vault::Redactor::for_values(&[]),
        }
    }
}

pub const MACHINE: MachineId = MachineId::from_u128(1);

/// Writes `event` into the closed store at `dir` as an earlier build did, past the rules a new
/// event is held to, so the store folds it on opening as it would an old log.
fn stored_before_admission(dir: &Path, seq: u64, at: Timestamp, by: Actor, event: ProjectEvent) {
    let db =
        rusqlite::Connection::open(dir.join(x100_store::DATABASE)).expect("the store's database");
    db.execute(
        "INSERT INTO events (seq, at, by, event) VALUES (?1, ?2, ?3, ?4)",
        rusqlite::params![
            seq as i64,
            at.as_millis() as i64,
            serde_json::to_string(&by).unwrap(),
            serde_json::to_string(&event).unwrap()
        ],
    )
    .expect("the event is stored");
}

/// The harness id of the setup's `n`th script.
pub fn harness_id(n: usize) -> HarnessId {
    HarnessId::from_u128(7 + n as u128)
}

/// A daemon's log in `dir` holding the machine and these settings, with its job clock: what the
/// router reads. Harnesses are added once they exist, with [`add_harnesses`].
pub fn daemon_log(
    dir: &Path,
    clock: Arc<dyn Clock>,
    settings: &DaemonSettings,
) -> (DaemonLog, Scheduler<DaemonState>) {
    let log = x100_store::open_daemon_log(dir, Arc::clone(&clock)).expect("a daemon log");
    let mut events = vec![DaemonEvent::MachineAdded(Machine {
        id: MACHINE,
        name: "local".into(),
        harnesses: Vec::new(),
        cap: 16,
        passed_over: Vec::new(),
    })];
    events.extend(
        all_settings(settings)
            .into_iter()
            .map(DaemonEvent::SettingChanged),
    );
    log.append_all(events.into_iter().map(|e| (Actor::Daemon, e)).collect())
        .expect("the daemon's log takes them");
    let jobs = Scheduler::new(log.clone(), clock);
    (log, jobs)
}

/// Records harnesses in the daemon's log as the daemon's discovery would, those named in `logins`
/// on that login.
pub fn add_harnesses(
    log: &DaemonLog,
    harnesses: &HashMap<HarnessId, Arc<dyn Harness>>,
    logins: &[(HarnessId, &str)],
) {
    let mut ids: Vec<_> = harnesses.keys().copied().collect();
    ids.sort();
    let events = ids
        .into_iter()
        .map(|id| {
            let h = &harnesses[&id];
            let record = x100_core::harness::Harness {
                id,
                kind: h.kind(),
                support: h.supports(),
                models: h.models(),
                login: logins
                    .iter()
                    .find(|(h, _)| *h == id)
                    .map(|(_, l)| x100_core::harness::Login((*l).into())),
                label: None,
                credential: None,
            };
            (Actor::Daemon, DaemonEvent::HarnessAdded(record))
        })
        .collect();
    log.append_all(events).expect("the daemon's log takes them");
}

/// Every setting as a change, so a log holds exactly these values.
fn all_settings(s: &DaemonSettings) -> Vec<DaemonSetting> {
    use DaemonSetting as D;
    vec![
        D::RetireAtContext(s.retire_at_context),
        D::RetireAfterTasks(s.retire_after_tasks),
        D::RetireAfterAge(s.retire_after_age),
        D::StallTimeout(s.stall_timeout),
        D::DefaultWaitDeadline(s.default_wait_deadline),
        D::MinimumRepeat(s.minimum_repeat),
        D::StartPackShare(s.start_pack_share),
        D::LastTurnLimit(s.last_turn_limit),
        D::TurnsWithoutProgress(s.turns_without_progress),
        D::StuckReviewAfter(s.stuck_review_after),
        D::StuckQueueAfter(s.stuck_queue_after),
        D::StuckDriverAfter(s.stuck_driver_after),
        D::StuckRenudgeAfter(s.stuck_renudge_after),
        D::CoolOff(s.cool_off),
        D::TerminalDriversPerLogin(s.terminal_drivers_per_login),
        D::NewWorkBelow(s.new_work_below),
        D::ChiefAndLeadsBelow(s.chief_and_leads_below),
        D::LimitFallback(s.limit_fallback),
        D::MemoryFloor(s.memory_floor),
        D::DiskFloor(s.disk_floor),
        D::BuildOutputCap(s.build_output_cap),
        D::BuildCleanupMargin(s.build_cleanup_margin),
        D::RunWithoutSandbox(s.run_without_sandbox),
        D::SandboxPrograms(s.sandbox_programs.clone()),
    ]
    .into_iter()
    .chain(s.projects_root.clone().map(D::ProjectsRoot))
    .collect()
}

/// The daemon's settings as its log holds them now.
pub fn settings_of(log: &DaemonLog) -> x100_orch::Settings {
    let log = log.clone();
    Arc::new(move || log.with_state(|d| d.settings().clone()))
}

/// What an orchestrator is made from, kept so the daemon can be started again on the same store.
struct Parts<'a> {
    dir: &'a Path,
    clock: &'a Arc<dyn Clock>,
    scripts: usize,
    daemon: &'a DaemonLog,
    daemon_jobs: &'a Scheduler<DaemonState>,
    desk: &'a Arc<Desk>,
    endpoints: &'a Endpoints,
    room: &'a Arc<Mutex<Option<x100_core::capacity::Room>>>,
    room_takes: &'a Arc<Mutex<Duration>>,
    on_room: &'a OnRoom,
    serial: bool,
    redactor: &'a x100_vault::Redactor,
}

impl Parts<'_> {
    /// A fake harness for each script, playing it from its start as a new daemon's would.
    fn harnesses(&self) -> HashMap<HarnessId, Arc<dyn x100_drivers::Harness>> {
        let mut harnesses: HashMap<HarnessId, Arc<dyn x100_drivers::Harness>> = HashMap::new();
        for n in 0..self.scripts {
            let path = self.dir.join(format!("script-{n}.toml"));
            let fake = FakeHarness::new(
                FAKE,
                &path,
                Arc::clone(self.clock),
                Some(Arc::clone(self.desk) as Arc<dyn DaemonTools>),
            )
            .expect("the fake harness");
            let recording = Recording {
                inner: Arc::new(fake),
                endpoints: Arc::clone(self.endpoints),
            };
            harnesses.insert(harness_id(n), Arc::new(recording));
        }
        harnesses
    }

    fn orchestrator(&self) -> Orchestrator {
        let (processes, _) =
            ProcessRegistry::open_and_reap(self.dir.join("drivers.json")).expect("registry");
        let room = Arc::clone(self.room);
        let room_takes = Arc::clone(self.room_takes);
        let on_room = Arc::clone(self.on_room);
        Orchestrator::new(Config {
            clock: Arc::clone(self.clock),
            // Every run rolls the same looks, as a daemon started with `--seed` does.
            dice: Arc::new(x100_core::dice::SeededDice::new(7)),
            harnesses: self.harnesses(),
            machine: MACHINE,
            daemon: self.daemon.clone(),
            daemon_jobs: self.daemon_jobs.clone(),
            settings: settings_of(self.daemon),
            processes: Arc::new(processes),
            desk: Arc::clone(self.desk),
            containment: uncontained(self.dir),
            redactor: self.redactor.clone(),
            serial: self.serial,
            room: Arc::new(move || {
                let hook = on_room.lock().expect("room hook").take();
                if let Some(hook) = hook {
                    hook();
                }
                let takes = *room_takes.lock().expect("room time");
                if !takes.is_zero() {
                    std::thread::sleep(takes);
                }
                *room.lock().expect("room")
            }),
            room_recheck: Duration::from_millis(50),
            wait_hold: x100_orch::WAIT_HOLD,
            data_dir: self.dir.join("data"),
        })
    }
}

impl World {
    pub async fn new(mut setup: Setup<'_>) -> World {
        let dir = tempfile::tempdir().expect("a temporary directory");
        // Code directories go under the test's own directory, never the builder's `~/x100`.
        setup
            .settings
            .projects_root
            .get_or_insert_with(|| dir.path().join("projects"));
        // These tests are about the organisation and run in-process, where the fake harness's
        // drivers need no sandbox to be told apart; containment is checked through the daemon.
        setup.settings.run_without_sandbox = true;
        let project = ProjectId::from_u128(1);
        let clock = FakeClock::new(START);
        let shared: Arc<dyn Clock> = Arc::new(clock.clone());
        let store_dir = x100_store::project_dir(&dir.path().join("data"), project);
        let store = ProjectStore::open(&store_dir, Arc::clone(&shared)).expect("a store");
        let scripts: Vec<&str> = std::iter::once(setup.script)
            .chain(setup.providers.iter().copied())
            .collect();
        let allowed = (0..scripts.len())
            .filter(|n| setup.allowed.is_none_or(|a| a.contains(n)))
            .map(harness_id)
            .collect();
        let ceo = x100_orch::new_id(&*shared, AgentId::new);
        let created = ProjectEvent::Created {
            ceo,
            charter: "Own Fernleaf's launch, from brief to a live site.".into(),
            effort: EffortRange::FULL,
            settings: ProjectSettings {
                ask_me_about: x100_core::action::AskMeAbout::HighRiskOnly,
                budget: setup.budget,

                review: Default::default(),
                sandbox: Default::default(),

                remote_repo: false,
                after_merge: None,
                reflection: setup.reflection,
                allowed,
            },
        };
        let mut events = vec![(Actor::Builder, created)];
        let code_dir = match setup.start {
            Start::SetUp | Start::BeforeInitialization => {
                Some(dir.path().join("projects").join("fernleaf"))
            }
            Start::Existing => {
                let existing = dir.path().join("existing");
                std::fs::create_dir_all(&existing).expect("the folder");
                std::fs::write(existing.join("README.md"), "# Shop\nAn old shop.\n")
                    .expect("its README");
                Some(existing)
            }
            Start::New => None,
        };
        if let Some(code) = code_dir {
            x100_store::Git::new(code.clone())
                .prepare()
                .expect("a repository");
            events.push((Actor::Builder, ProjectEvent::CodeDirSet { dir: code }));
        }
        if matches!(setup.start, Start::SetUp | Start::BeforeInitialization) {
            let identity = x100_core::project::Identity {
                name: "Fernleaf".into(),
                intent: "A waitlist page for Fernleaf, a plant shop.".into(),
            };
            events.push((Actor::Agent(ceo), ProjectEvent::SetUp(identity)));
        }
        if setup.start == Start::SetUp {
            // As `set_up_project` leaves a new project: initialized, so its team can be formed.
            events.push((Actor::Agent(ceo), ProjectEvent::ProjectInitialized));
        }
        store.log.append_all(events).expect("created");
        let store = match setup.start {
            Start::BeforeInitialization => {
                let lead = x100_core::agent::Agent {
                    id: x100_orch::new_id(&*shared, AgentId::new),
                    role: "Dev".into(),
                    charter: "Builds.".into(),
                    position: x100_core::agent::Position::Lead {
                        effort: EffortRange::FULL,
                        budget: Money::from_dollars(10),
                    },
                    appearance: Default::default(),
                    max_concurrency: 1,
                };
                let seq = store.log.last().map_or(1, |s| s.0 + 1);
                drop(store);
                stored_before_admission(
                    &store_dir,
                    seq,
                    clock.now(),
                    Actor::Agent(ceo),
                    ProjectEvent::AgentAdded(lead),
                );
                ProjectStore::open(&store_dir, Arc::clone(&shared)).expect("the store again")
            }
            _ => store,
        };

        let (daemon, daemon_jobs) = daemon_log(
            &dir.path().join("daemon"),
            Arc::clone(&shared),
            &setup.settings,
        );
        let settings = settings_of(&daemon);
        let desk = Desk::new(Arc::clone(&settings), x100_vault::Redactor::for_values(&[]));
        let tools = match setup.serve {
            true => Some(
                ToolServer::start(Arc::clone(&desk))
                    .await
                    .expect("a tools server"),
            ),
            false => None,
        };
        let endpoints = Endpoints::default();
        let ids: Vec<HarnessId> = (0..scripts.len()).map(harness_id).collect();
        for (n, text) in scripts.iter().enumerate() {
            std::fs::write(dir.path().join(format!("script-{n}.toml")), text).expect("the script");
        }
        let room = Arc::new(Mutex::new(None));
        let room_takes = Arc::new(Mutex::new(Duration::ZERO));
        let on_room = OnRoom::default();
        let parts = Parts {
            dir: dir.path(),
            clock: &shared,
            scripts: scripts.len(),
            daemon: &daemon,
            daemon_jobs: &daemon_jobs,
            desk: &desk,
            endpoints: &endpoints,
            room: &room,
            room_takes: &room_takes,
            on_room: &on_room,
            serial: setup.serial,
            redactor: &setup.redactor,
        };
        let logins: Vec<_> = setup
            .logins
            .iter()
            .map(|(n, l)| (harness_id(*n), *l))
            .collect();
        add_harnesses(&daemon, &parts.harnesses(), &logins);
        let orch = parts.orchestrator();
        let scheduler = Scheduler::new(store.log.clone(), shared);
        orch.attach(project, store.clone(), scheduler.clone());
        World {
            dir,
            clock,
            store,
            project,
            ceo,
            orch,
            scheduler,
            daemon,
            daemon_jobs,
            harnesses: ids,
            desk,
            tools,
            endpoints,
            room,
            room_takes,
            on_room,
            redactor: setup.redactor,
        }
    }

    /// Stops the orchestrator as a daemon that stops does, then starts a new one on the same store,
    /// logs and clock, with new drivers, as the daemon does when it starts again.
    pub async fn restart(&mut self) {
        self.restart_with(|_| {}).await;
    }

    /// As [`World::restart`], with `between` run on the store while no daemon holds it: what a
    /// daemon appended just before it stopped, before it could act on it.
    pub async fn restart_with(&mut self, between: impl FnOnce(&ProjectStore)) {
        assert!(self.tools.is_none(), "a restart serves no tools");
        self.orch.shutdown().await;
        between(&self.store);
        let shared: Arc<dyn Clock> = Arc::new(self.clock.clone());
        self.desk = Desk::new(
            settings_of(&self.daemon),
            x100_vault::Redactor::for_values(&[]),
        );
        let parts = Parts {
            dir: self.dir.path(),
            clock: &shared,
            scripts: self.harnesses.len(),
            daemon: &self.daemon,
            daemon_jobs: &self.daemon_jobs,
            desk: &self.desk,
            endpoints: &self.endpoints,
            room: &self.room,
            room_takes: &self.room_takes,
            on_room: &self.on_room,
            serial: true,
            redactor: &self.redactor,
        };
        self.orch = parts.orchestrator();
        self.scheduler = Scheduler::new(self.store.log.clone(), shared);
        self.orch
            .attach(self.project, self.store.clone(), self.scheduler.clone());
    }

    /// As [`World::restart`], with the stored log changed by `rewrite` while no daemon holds it,
    /// and read again from disk: a log as a daemon of an earlier build wrote it, which no append
    /// of this build's could make. The store is read from a copy of its directory, since the
    /// stopped orchestrator's handles keep the lock on the first.
    pub async fn restart_rewritten(&mut self, rewrite: impl FnOnce(&rusqlite::Connection)) {
        self.orch.shutdown().await;
        let from = self.store.dir.clone();
        let to = self.dir.path().join("rewritten");
        copy_dir(&from, &to);
        let lock = to.join("store.lock");
        let _ = std::fs::remove_file(&lock);
        let db = rusqlite::Connection::open(to.join(x100_store::DATABASE)).expect("the database");
        rewrite(&db);
        drop(db);
        let shared: Arc<dyn Clock> = Arc::new(self.clock.clone());
        self.store = ProjectStore::open(&to, shared).expect("the rewritten store");
        self.restart().await;
    }

    pub fn state(&self) -> ProjectState {
        self.store.log.state()
    }

    /// The project's code directory.
    pub fn project_dir(&self) -> PathBuf {
        self.state()
            .project()
            .and_then(|p| p.code_dir.clone())
            .expect("the project has a code directory")
    }

    /// Where code directories are made.
    pub fn projects_root(&self) -> PathBuf {
        self.dir.path().join("projects")
    }

    /// The builder's message to the CEO.
    pub async fn say(&self, body: &str) -> MessageId {
        self.say_with(body, vec![]).await
    }

    pub async fn say_with(&self, body: &str, attachments: Vec<FileId>) -> MessageId {
        self.orch
            .send_chat(self.project, body.into(), attachments, None)
            .await
            .expect("the message is sent")
            .message
    }

    /// A message to a project that is set up, which the chief takes up as new work: the builder's
    /// task, as `start_task` would make it, then the message, which wakes the chief with that task
    /// current. A message alone opens no task; this stands in for the chief's decision, for tests
    /// about what comes after it.
    pub async fn send(&self, body: &str) -> TaskId {
        let task = TaskId::new(x100_core::id::Ulid::from_parts(
            self.clock.now().as_millis(),
            id_bits(body),
        ));
        let opened = ProjectEvent::TaskOpened {
            task: x100_core::task::Task {
                id: task,
                title: body.lines().next().unwrap_or(body).to_owned(),
                ask: body.to_owned(),
                part: None,
                raised_by: x100_core::party::Party::Agent(self.ceo),
                attachments: vec![],
                parent: None,
                serves: Some(x100_core::spec::SpecPart {
                    spec: x100_core::spec::SpecKind::Brd,
                    section: None,
                    item: None,
                }),
                also_serves: vec![],
                spec_ids: vec![],
                codebases: vec![],
            },
            opening: x100_core::task::Opening::Delegated(x100_core::task::Assignment {
                delegator: x100_core::party::Party::Builder,
                assignee: self.ceo,
                effort: x100_core::effort::Effort::High,
                models: vec![],
                parent_tier: None,
                handed_from: None,
                fresh: false,
            }),
        };
        self.store
            .log
            .append(Actor::Agent(self.ceo), opened)
            .expect("the task opens");
        self.say(body).await;
        task
    }

    /// Waits until nothing more happens without the builder or the clock: no turn running or
    /// starting, and nothing in any inbox waiting for one, but for an agent waiting for a driver.
    pub async fn settle(&self) {
        self.until("everything settles", quiet).await;
    }

    /// Waits until the turn loop has seen every driver task it started end, asking the loop
    /// itself, so a driver it started meanwhile counts. Fails after the usual wait.
    pub async fn drivers_done(&self) {
        let started = std::time::Instant::now();
        loop {
            let running = self.orch.drivers_running(self.project).await;
            if running == Some(0) {
                return;
            }
            if started.elapsed() > WAIT {
                panic!(
                    "driver tasks still running: {running:?}\n{}",
                    self.summary()
                );
            }
            tokio::task::yield_now().await;
        }
    }

    /// Waits, following the log, until `done` holds.
    pub async fn until(&self, what: &str, done: impl Fn(&ProjectState) -> bool) {
        let (_, mut events) = self.store.log.snapshot_and_follow();
        loop {
            if self.store.log.with_state(&done) {
                return;
            }
            match tokio::time::timeout(WAIT, events.recv()).await {
                Ok(Some(_)) => {}
                _ => panic!("timed out waiting until {what}\n{}", self.summary()),
            }
        }
    }

    /// Moves the clock to `at` and fires what is due, acting on each job as the daemon does.
    pub async fn clock_to(&self, at: Timestamp) {
        self.clock.set(at).expect("the clock only moves on");
        let scheduler = self.scheduler.clone();
        let fired = tokio::task::spawn_blocking(move || {
            let mut fired = Vec::new();
            scheduler.fire_due(|f| fired.push(f)).expect("jobs fire");
            fired
        })
        .await
        .unwrap();
        for f in fired {
            self.orch
                .job_fired(self.project, f.job, f.at)
                .await
                .expect("the orchestrator acts on the job");
        }
        let jobs = self.daemon_jobs.clone();
        let fired = tokio::task::spawn_blocking(move || {
            let mut fired = Vec::new();
            jobs.fire_due(|f| fired.push(f))
                .expect("the daemon's jobs fire");
            fired
        })
        .await
        .unwrap();
        for f in fired {
            self.orch.daemon_job_fired(f.job).await;
        }
    }

    pub fn log(&self) -> Vec<Envelope<ProjectEvent>> {
        self.store.log.read_after(None, 100_000).expect("the log")
    }

    /// The log read back from the store folds into the state the store holds. The orchestrator
    /// goes on appending while this reads, so the state is taken first and the log is folded as
    /// far as that state had got.
    pub fn assert_log_folds(&self) {
        let state = self.state();
        let upto = state.seq();
        let events: Vec<_> = self
            .log()
            .into_iter()
            .take_while(|e| Some(e.seq) <= upto)
            .collect();
        let folded = ProjectState::fold(&events).expect("the log folds");
        assert_eq!(folded, state, "the stored log folds into the live state");
    }

    pub fn agent(&self, role: &str) -> AgentId {
        agent(&self.state(), role)
    }

    /// Stops every driver and checks that no process of ours is left.
    pub async fn finish(self) {
        self.orch.shutdown().await;
        let left =
            std::fs::read_to_string(self.dir.path().join("drivers.json")).unwrap_or_default();
        assert!(
            left.trim() == "{}" || left.is_empty(),
            "drivers left: {left}"
        );
        self.assert_log_folds();
    }

    pub fn summary(&self) -> String {
        let s = self.state();
        let mut out = String::new();
        for a in s.agents() {
            let drivers: Vec<_> = a
                .drivers
                .iter()
                .filter_map(|d| s.driver(*d))
                .map(|d| d.state.name())
                .collect();
            out.push_str(&format!(
                "{} {:?} waiting={} waits={} tasks={} drivers={drivers:?}\n",
                a.role,
                a.state.name(),
                a.inbox.waiting().count(),
                a.waits.len(),
                a.open_tasks.len()
            ));
        }
        let log = self.log();
        for a in s.agents() {
            let items: Vec<String> = log
                .iter()
                .filter_map(|e| match &e.event {
                    ProjectEvent::Agent {
                        agent,
                        event: x100_core::agent::AgentEvent::Delivered { what, .. },
                    } if *agent == a.id => {
                        let what = format!("{what:?}");
                        Some(format!(
                            "{}:{}",
                            e.seq.0,
                            what.chars().take(40).collect::<String>()
                        ))
                    }
                    _ => None,
                })
                .collect();
            out.push_str(&format!("{} was given [{}]\n", a.role, items.join(" | ")));
            let said: Vec<String> = self
                .store
                .transcripts
                .read(a.id, None, 1_000)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|(_, e)| match e.item {
                    x100_core::transcript::Item::ToolCall { name, .. } => {
                        Some(format!("call {name}"))
                    }
                    x100_core::transcript::Item::ToolResult {
                        output, is_error, ..
                    } => Some(format!(
                        "{} {}",
                        if is_error { "refused" } else { "result" },
                        output.chars().take(120).collect::<String>()
                    )),
                    x100_core::transcript::Item::TurnStarted => Some("turn".into()),
                    x100_core::transcript::Item::StartPack { text } => Some(format!(
                        "pack(role line: {:?})",
                        text.lines().find(|l| l.starts_with("ROLE"))
                    )),
                    x100_core::transcript::Item::Text { text } => Some(format!(
                        "said {}",
                        text.chars().take(300).collect::<String>()
                    )),
                    _ => None,
                })
                .collect();
            let tail = said.len().saturating_sub(12);
            out.push_str(&format!("  {} did: {}\n", a.role, said[tail..].join(" / ")));
            let packs: Vec<&String> = said.iter().filter(|l| l.starts_with("pack")).collect();
            out.push_str(&format!("  {} packs: {packs:?}\n", a.role));
        }
        for t in s.tasks() {
            let review = t
                .state
                .review()
                .map_or(String::new(), |r| format!(" ({})", r.words()));
            let events: Vec<String> = log
                .iter()
                .filter_map(|e| match &e.event {
                    ProjectEvent::Task { task, event } if *task == t.task.id => {
                        Some(format!("{}:{:?}:{}", e.seq.0, e.by, event.name()))
                    }
                    _ => None,
                })
                .collect();
            out.push_str(&format!(
                "task {:?}: {}{review} [{}]\n",
                t.task.title,
                t.state.name(),
                events.join(" ")
            ));
        }
        for d in s.drivers() {
            if let DriverState::Failed(f) = &d.state {
                out.push_str(&format!("driver {} failed: {f:?}\n", d.driver.id));
            }
        }
        let failed: Vec<_> = s.actions().filter_map(|a| a.error.clone()).collect();
        out.push_str(&format!("failed calls: {failed:#?}\n"));
        out
    }
}

/// The branch an agent's work is on: its branch for its task, for a lead or a worker with one
/// task, or its own for the chief.
pub fn branch_of(state: &ProjectState, agent: AgentId) -> String {
    let mut ours = state.branches().filter(|b| b.worker == agent);
    match (ours.next(), ours.next()) {
        (Some(b), None) => b.name.clone(),
        (None, _) => format!("x100/{agent}"),
        (Some(_), Some(_)) => panic!("{agent} has a branch for more than one task"),
    }
}

/// The worktree an agent works in for `task`.
pub fn task_worktree(project: &Path, agent: AgentId, task: TaskId) -> PathBuf {
    x100_store::Git::new(project.to_path_buf()).task_worktree_path(agent, task)
}

pub fn agent(state: &ProjectState, role: &str) -> AgentId {
    state
        .agents()
        .find(|a| a.role == role)
        .map(|a| a.id)
        .unwrap_or_else(|| panic!("no agent {role}"))
}

pub fn quiet(s: &ProjectState) -> bool {
    let busy = s.drivers().any(|d| {
        matches!(
            d.state,
            DriverState::Starting | DriverState::Running | DriverState::Compacting
        )
    });
    // An agent waiting for a driver keeps its items until something changes that could help.
    let waits_for_driver = |a: &x100_core::fold::AgentRecord| {
        matches!(
            a.state,
            x100_core::agent::AgentState::Waiting(x100_core::agent::Waiting::ForDriver(_))
        )
    };
    !busy
        && s.agents()
            .all(|a| a.inbox.waiting().next().is_none() || waits_for_driver(a))
}

/// Each event's kind, for comparing runs whose ids and times differ.
pub fn kinds(log: &[Envelope<ProjectEvent>]) -> Vec<String> {
    log.iter().map(|e| kind(&e.event)).collect()
}

pub fn kind(e: &ProjectEvent) -> String {
    let value = serde_json::to_value(e).expect("events serialise");
    let outer = match &value {
        serde_json::Value::Object(m) => m.keys().next().cloned().unwrap_or_default(),
        serde_json::Value::String(s) => s.clone(),
        _ => String::new(),
    };
    match e {
        ProjectEvent::Agent { event, .. } => format!("Agent.{}", event.name()),
        ProjectEvent::Driver { event, .. } => format!("Driver.{}", event.name()),
        ProjectEvent::Task { event, .. } => format!("Task.{}", event.name()),
        ProjectEvent::Job { event, .. } => format!("Job.{}", event.name()),
        ProjectEvent::Action { event, .. } => format!("Action.{}", event.name()),
        _ => outer,
    }
}

pub fn read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// What `agent` wrote into the project itself, as git sees it: files changed in its worktrees,
/// its own and each of its tasks', and commits on its branches that are not merges and are on no
/// worker's branch and not on main. Empty for an agent that handed all of its work out.
pub fn written_by_itself(project: &Path, s: &ProjectState, agent: AgentId) -> Vec<String> {
    let git = |dir: &Path, args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .expect("git runs");
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let exists = |rev: &str| {
        std::process::Command::new("git")
            .arg("-C")
            .arg(project)
            .args(["rev-parse", "--verify", "--quiet", rev])
            .output()
            .expect("git runs")
            .status
            .success()
    };
    // An agent's own branch, if it has one, and its branch for each task.
    let branches_of = |a: AgentId| -> Vec<(String, PathBuf)> {
        let git = x100_store::Git::new(project);
        let mut out: Vec<(String, PathBuf)> = s
            .branches()
            .filter(|b| b.worker == a)
            .map(|b| (b.name.clone(), git.task_worktree_path(a, b.task)))
            .collect();
        let own = format!("x100/{a}");
        if exists(&own) {
            out.push((own, git.worktree_path(a)));
        }
        out
    };
    let mine = branches_of(agent);
    let mut own: Vec<String> = mine
        .iter()
        .filter(|(_, dir)| dir.exists())
        .flat_map(|(_, dir)| {
            git(dir, &["status", "--porcelain"])
                .lines()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .map(|l| format!("in its worktree: {l}"))
        .collect();
    if mine.is_empty() {
        return own;
    }
    let workers: Vec<String> = s
        .project()
        .unwrap()
        .team
        .members()
        .filter(|(_, p)| matches!(p, x100_core::agent::Position::Worker { .. }))
        .flat_map(|(id, _)| branches_of(id).into_iter().map(|(b, _)| b))
        .collect();
    let mut args = vec![
        "log".to_owned(),
        "--no-merges".into(),
        "--format=committed: %s".into(),
    ];
    args.extend(mine.into_iter().map(|(b, _)| b));
    args.push("--not".into());
    args.extend(workers);
    // What is on main came through landings: a branch that took main in holds their squash
    // commits, which its agent did not write.
    args.push("HEAD".into());
    // The commit the project began from, which no agent wrote.
    args.extend(
        git(project, &["rev-list", "--max-parents=0", "HEAD"])
            .lines()
            .map(str::to_owned),
    );
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    own.extend(git(project, &args).lines().map(str::to_owned));
    own
}

/// A harness that notes the tools endpoint each driver is started with, as a test reading the
/// harness's side of the wire would.
/// No sandbox and no proxy: the in-process tests run their drivers with the daemon's
/// `run_without_sandbox` setting on.
pub fn uncontained(dir: &Path) -> Containment {
    Containment {
        backend: Err("in-process tests make no sandbox".into()),
        dir: dir.join("sb"),
        tag: "t".into(),
        programs: Vec::new(),
        toolchain: Default::default(),
        builds: None,
        proxy: None,
        private: x100_orch::Private::default(),
    }
}

pub struct Recording {
    pub inner: Arc<dyn Harness>,
    pub endpoints: Endpoints,
}

#[async_trait]
impl Harness for Recording {
    fn kind(&self) -> HarnessKind {
        self.inner.kind()
    }

    fn models(&self) -> Vec<ModelOffer> {
        self.inner.models()
    }

    fn supports(&self) -> Support {
        self.inner.supports()
    }

    async fn start(&self, spec: DriverSpec) -> Result<DriverHandle, StartError> {
        if let Some(endpoint) = &spec.tools {
            self.endpoints
                .lock()
                .expect("endpoints lock")
                .insert(spec.driver, endpoint.clone());
        }
        self.inner.start(spec).await
    }
}

/// A number from a message's words, for a task id that differs between messages sent in the same
/// millisecond and is the same on every run.
fn id_bits(body: &str) -> u128 {
    body.bytes().fold(0xcbf2_9ce4_8422_2325_u128, |h, b| {
        (h ^ u128::from(b)).wrapping_mul(0x1_0000_01b3)
    }) & ((1 << 80) - 1)
}

/// Copies a directory and everything in it.
fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).expect("the copy's directory");
    for entry in std::fs::read_dir(from).expect("the directory reads") {
        let entry = entry.expect("an entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("its type").is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).expect("the file copies");
        }
    }
}
