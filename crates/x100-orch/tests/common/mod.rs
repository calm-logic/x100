#![allow(dead_code)]

pub mod cards;
pub mod mcp;
mod recording;

pub use recording::Recording;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use x100_core::effort::EffortRange;
use x100_core::event::{DaemonEvent, Envelope, ProjectEvent};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::harness::Machine;
use x100_core::id::{AgentId, FileId, HarnessId, MachineId, MessageId, ProjectId, TaskId};
use x100_core::money::Money;
use x100_core::party::Actor;
use x100_core::project::Settings as ProjectSettings;
use x100_core::run::{Lease, LeaseState};
use x100_core::settings::{DaemonSetting, DaemonSettings};
use x100_core::thread::{InputKind, ItemBody};
use x100_core::time::{Clock, FakeClock, Timestamp};
use x100_harness::fake::{DaemonTools, FakeHarness};
use x100_harness::{Harness, ToolEndpoint};
use x100_jobs::Scheduler;
use x100_orch::{Config, Containment, Desk, Orchestrator, ProcessRegistry, ToolServer};
use x100_store::{DaemonLog, ProjectStore};

pub const FAKE: &str = env!("CARGO_BIN_EXE_x100-orch-fake-harness");

pub const START: Timestamp = Timestamp::from_millis(1_794_387_600_000);
pub const WAIT: Duration = Duration::from_secs(60);

pub const HUNG: Duration = Duration::from_secs(600);
pub const HOUR: Duration = Duration::from_secs(3600);

pub struct World {
    pub dir: tempfile::TempDir,
    pub clock: FakeClock,
    pub store: ProjectStore,
    pub project: ProjectId,
    pub lead: AgentId,
    pub orch: Orchestrator,
    pub scheduler: Scheduler<ProjectState>,
    pub daemon: DaemonLog,
    pub daemon_jobs: Scheduler<DaemonState>,
    pub harnesses: Vec<HarnessId>,
    pub desk: Arc<Desk>,
    pub tools: Option<ToolServer>,
    pub endpoints: Endpoints,
    pub starts: Starts,
    pub modes: Modes,
    pub room: Arc<Mutex<Option<x100_core::capacity::Room>>>,
    pub room_takes: Arc<Mutex<Duration>>,
    pub on_room: OnRoom,
    pub redactor: x100_vault::Redactor,
    pub review_refusals_expected: std::sync::atomic::AtomicBool,
}

impl Drop for World {
    fn drop(&mut self) {
        if std::thread::panicking()
            || self
                .review_refusals_expected
                .load(std::sync::atomic::Ordering::SeqCst)
        {
            return;
        }
        let refused = refused_reviews(&self.log());
        assert!(
            refused.is_empty(),
            "a scripted `review` was refused, so a turn reviews from a run that may not: {refused:?}"
        );
    }
}

pub async fn follow_until(store: &ProjectStore, done: impl Fn(&ProjectState) -> bool) -> bool {
    let (_, mut events) = store.log.snapshot_and_follow();
    loop {
        if store.log.with_state(&done) {
            return true;
        }
        match tokio::time::timeout(WAIT, events.recv()).await {
            Ok(Some(_)) => {}
            _ => return false,
        }
    }
}

pub fn refused_reviews(log: &[Envelope<ProjectEvent>]) -> Vec<String> {
    use x100_core::action::{ActionEvent, Request};
    use x100_core::tool::ToolCall;
    let reviews: std::collections::HashSet<_> = log
        .iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::ActionProposed(a)
                if matches!(
                    a.request,
                    Request::Tool {
                        call: ToolCall::Review { .. },
                        ..
                    }
                ) =>
            {
                Some(a.id)
            }
            _ => None,
        })
        .collect();
    log.iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::Action {
                action,
                event: ActionEvent::Failed { error },
            } if reviews.contains(action) => Some(error.clone()),
            _ => None,
        })
        .collect()
}

pub type OnRoom = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;

pub type Endpoints = Arc<Mutex<HashMap<Lease, ToolEndpoint>>>;

pub type Starts = Arc<Mutex<Vec<Lease>>>;

#[derive(Debug, Clone, Copy)]
pub struct Mode {
    pub lease: Lease,
    pub code_mode: bool,
    pub long_history: bool,
}

pub type Modes = Arc<Mutex<Vec<Mode>>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    Fernleaf,
    Existing,
}

pub struct Setup<'a> {
    pub script: &'a str,
    pub providers: &'a [&'a str],
    pub allowed: Option<&'a [usize]>,
    pub budget: Money,
    pub settings: DaemonSettings,
    pub reflection: x100_core::signal::ReflectionSettings,
    pub serve: bool,
    pub logins: &'a [(usize, &'a str)],
    pub start: Start,
    pub files: &'a [(&'a str, &'a str)],
    pub serial: bool,
    pub redactor: x100_vault::Redactor,
    pub before_forget: Option<x100_orch::BeforeForget>,
}

impl<'a> Setup<'a> {
    pub fn new(script: &'a str) -> Self {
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
            start: Start::Fernleaf,
            files: &[],
            serial: true,
            redactor: x100_vault::Redactor::for_values(&[]),
            before_forget: None,
        }
    }
}

pub const MACHINE: MachineId = MachineId::from_u128(1);

pub fn harness_id(n: usize) -> HarnessId {
    HarnessId::from_u128(7 + n as u128)
}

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
        reach: x100_core::machine::Reach::Here,
        risk_floor: x100_core::action::Risk::Low,
        health: None,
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
        D::StuckConnectionAfter(s.stuck_connection_after),
        D::StuckRenudgeAfter(s.stuck_renudge_after),
        D::CoolOff(s.cool_off),
        D::TerminalConnectionsPerLogin(s.terminal_connections_per_login),
        D::NewWorkBelow(s.new_work_below),
        D::LeadAndDelegatorsBelow(s.lead_and_delegators_below),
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

pub fn settings_of(log: &DaemonLog) -> x100_orch::Settings {
    let log = log.clone();
    Arc::new(move || log.with_state(|d| d.settings().clone()))
}

struct Parts<'a> {
    dir: &'a Path,
    clock: &'a Arc<dyn Clock>,
    scripts: usize,
    daemon: &'a DaemonLog,
    daemon_jobs: &'a Scheduler<DaemonState>,
    desk: &'a Arc<Desk>,
    endpoints: &'a Endpoints,
    starts: &'a Starts,
    modes: &'a Modes,
    room: &'a Arc<Mutex<Option<x100_core::capacity::Room>>>,
    room_takes: &'a Arc<Mutex<Duration>>,
    on_room: &'a OnRoom,
    serial: bool,
    redactor: &'a x100_vault::Redactor,
    before_forget: Option<x100_orch::BeforeForget>,
}

impl Parts<'_> {
    fn harnesses(&self) -> HashMap<HarnessId, Arc<dyn x100_harness::Harness>> {
        let mut harnesses: HashMap<HarnessId, Arc<dyn x100_harness::Harness>> = HashMap::new();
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
                starts: Arc::clone(self.starts),
                modes: Arc::clone(self.modes),
            };
            harnesses.insert(harness_id(n), Arc::new(recording));
        }
        harnesses
    }

    fn orchestrator(&self) -> Orchestrator {
        let (processes, _) =
            ProcessRegistry::open_and_reap(self.dir.join("connections.json")).expect("registry");
        if let Some(hook) = &self.before_forget {
            processes.before_forget(Arc::clone(hook));
        }
        let room = Arc::clone(self.room);
        let room_takes = Arc::clone(self.room_takes);
        let on_room = Arc::clone(self.on_room);
        Orchestrator::new(Config {
            clock: Arc::clone(self.clock),
            harnesses: self.harnesses(),
            machine: MACHINE,
            machines: x100_orch::Machines::new(Err("No remote machine in this test".into())),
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
        setup
            .settings
            .projects_root
            .get_or_insert_with(|| dir.path().join("projects"));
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
        let lead = x100_orch::new_id(&*shared, AgentId::new);
        let created = ProjectEvent::Created {
            name: "Fernleaf".into(),
            lead,
            settings: ProjectSettings {
                ask_me_about: x100_core::action::AskMeAbout::HighRiskOnly,
                budget: setup.budget,

                review: Default::default(),
                sandbox: Default::default(),

                remote_repo: false,
                specs: true,
                spec_dir: "specs".into(),
                max_delegation_depth: x100_core::project::MAX_DELEGATION_DEPTH,
                max_open_children: x100_core::project::MAX_OPEN_CHILDREN,
                code_mode: false,
                effort: EffortRange::FULL,
                after_merge: None,
                pipeline: Vec::new(),
                reflection: setup.reflection,
                allowed,
            },
        };
        let mut events = vec![(Actor::Builder, created)];
        let code_dir = match setup.start {
            Start::Fernleaf => dir.path().join("projects").join("fernleaf"),
            Start::Existing => {
                let existing = dir.path().join("existing");
                std::fs::create_dir_all(&existing).expect("the folder");
                std::fs::write(existing.join("README.md"), "# Shop\nAn old shop.\n")
                    .expect("its README");
                existing
            }
        };
        for (path, text) in setup.files {
            let at = code_dir.join(path);
            std::fs::create_dir_all(at.parent().expect("a folder")).expect("the folder");
            std::fs::write(at, text).expect("the file");
        }
        x100_store::Git::new(code_dir.clone())
            .prepare()
            .expect("a repository");
        events.push((Actor::Builder, ProjectEvent::CodeDirSet { dir: code_dir }));
        if setup.start == Start::Fernleaf {
            let identity = x100_core::project::Identity {
                name: "Fernleaf".into(),
                intent: "A waitlist page for Fernleaf, a plant shop.".into(),
            };
            events.push((Actor::Agent(lead), ProjectEvent::Renamed(identity)));
        }
        store.log.append_all(events).expect("created");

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
        let starts = Starts::default();
        let modes = Modes::default();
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
            starts: &starts,
            modes: &modes,
            room: &room,
            room_takes: &room_takes,
            on_room: &on_room,
            serial: setup.serial,
            redactor: &setup.redactor,
            before_forget: setup.before_forget.clone(),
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
            lead,
            orch,
            scheduler,
            daemon,
            daemon_jobs,
            harnesses: ids,
            desk,
            tools,
            endpoints,
            starts,
            modes,
            room,
            room_takes,
            on_room,
            redactor: setup.redactor,
            review_refusals_expected: std::sync::atomic::AtomicBool::new(false),
        }
    }

    pub fn expect_review_refusals(&self) {
        self.review_refusals_expected
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    pub async fn restart(&mut self) {
        self.restart_with(|_| {}).await;
    }

    pub async fn restart_with(&mut self, between: impl FnOnce(&ProjectStore)) {
        assert!(self.tools.is_none(), "a restart serves no tools");
        self.orch.shutdown().await;
        between(&self.store);
        self.reattach();
    }

    pub async fn crash(&mut self) {
        assert!(self.tools.is_none(), "a restart serves no tools");
        self.orch.crash().await;
        x100_orch::recover(&self.store, &self.clock).expect("the store recovers");
        self.reattach();
    }

    pub fn rescript(&self, script: &str) {
        std::fs::write(self.dir.path().join("script-0.toml"), script).expect("the script");
    }

    pub fn code_modes(&self) -> Vec<bool> {
        self.started().iter().map(|m| m.code_mode).collect()
    }

    pub fn started(&self) -> Vec<Mode> {
        self.modes.lock().expect("modes lock").clone()
    }

    pub fn starts(&self) -> Vec<Lease> {
        self.starts.lock().expect("starts lock").clone()
    }

    fn reattach(&mut self) {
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
            starts: &self.starts,
            modes: &self.modes,
            room: &self.room,
            room_takes: &self.room_takes,
            on_room: &self.on_room,
            serial: true,
            redactor: &self.redactor,
            before_forget: None,
        };
        self.orch = parts.orchestrator();
        self.scheduler = Scheduler::new(self.store.log.clone(), shared);
        self.orch
            .attach(self.project, self.store.clone(), self.scheduler.clone());
    }

    pub fn state(&self) -> ProjectState {
        self.store.log.state()
    }

    pub fn system_prompt(&self, lease: Lease) -> Option<String> {
        self.recorded_input(lease, InputKind::StartPack)
    }

    pub fn initial_context(&self, lease: Lease) -> Option<String> {
        self.recorded_input(lease, InputKind::InitialContext)
    }

    fn recorded_input(&self, lease: Lease, expected: InputKind) -> Option<String> {
        let agent = self.state().lease(lease)?.run.agent;
        let mut after = None;
        loop {
            let page = self.store.threads.read_agent(agent, after, 200).ok()?;
            let (last, _) = page.last()?;
            after = Some(*last);
            let found = page.into_iter().find_map(|(_, item)| match item.body {
                ItemBody::Input { kind, text, .. }
                    if item.lease == Some(lease) && kind == expected =>
                {
                    Some(text)
                }
                _ => None,
            });
            if found.is_some() {
                return found;
            }
        }
    }

    pub fn project_dir(&self) -> PathBuf {
        self.state()
            .project()
            .and_then(|p| p.code_dir.clone())
            .expect("the project has a code directory")
    }

    pub fn projects_root(&self) -> PathBuf {
        self.dir.path().join("projects")
    }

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
                conversation: None,
                raised_by: x100_core::party::Party::Agent(self.lead),
                attachments: vec![],
                parent: None,
                specs: vec![],
                codebases: vec![],
            },
            opening: x100_core::task::Opening::Delegated(x100_core::task::Assignment {
                reuse: None,
                delegator: x100_core::party::Party::Builder,
                assignee: self.lead,
                effort: x100_core::effort::Effort::High,
                image_generation: false,
                models: vec![],
                parent_tier: None,
                parent_run: None,
                handed_from: None,
            }),
        };
        let started = ProjectEvent::Task {
            task,
            event: x100_core::task::TaskEvent::Started,
        };
        self.store
            .log
            .append_all(vec![
                (Actor::Agent(self.lead), opened),
                (Actor::Daemon, started),
            ])
            .expect("the task opens");
        self.say(body).await;
        task
    }

    pub async fn settle(&self) {
        let started = std::time::Instant::now();
        loop {
            self.until("everything settles", quiet).await;
            if self.orch.turns_in_flight().await == 0 && self.store.log.with_state(quiet) {
                return;
            }
            assert!(
                started.elapsed() <= WAIT,
                "timed out waiting until turn notices settle\n{}",
                self.summary()
            );
            tokio::task::yield_now().await;
        }
    }

    pub async fn leases_done(&self) {
        let started = std::time::Instant::now();
        loop {
            let running = self.orch.leases_running(self.project).await;
            if running == Some(0) {
                return;
            }
            if started.elapsed() > WAIT {
                panic!(
                    "connection tasks still running: {running:?}\n{}",
                    self.summary()
                );
            }
            tokio::task::yield_now().await;
        }
    }

    pub async fn until(&self, what: &str, done: impl Fn(&ProjectState) -> bool) {
        if !follow_until(&self.store, done).await {
            panic!("timed out waiting until {what}\n{}", self.summary());
        }
    }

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

    pub async fn finish(self) {
        self.orch.shutdown().await;
        let left =
            std::fs::read_to_string(self.dir.path().join("connections.json")).unwrap_or_default();
        assert!(
            left.trim() == "{}" || left.is_empty(),
            "connections left: {left}"
        );
        self.assert_log_folds();
    }

    pub fn summary(&self) -> String {
        let s = self.state();
        let mut out = String::new();
        for a in s.agents() {
            let leases: Vec<_> = a
                .leases
                .iter()
                .filter_map(|d| s.lease(*d))
                .map(|d| d.state.name())
                .collect();
            out.push_str(&format!(
                "{} {:?} waiting={} waits={} tasks={} connections={leases:?}\n",
                a.name,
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
            out.push_str(&format!("{} was given [{}]\n", a.name, items.join(" | ")));
            let said: Vec<String> = self
                .store
                .threads
                .read_agent(a.id, None, 1_000)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|(_, e)| match e.body {
                    x100_core::thread::ItemBody::ToolCall { name, .. } => {
                        Some(format!("call {name}"))
                    }
                    x100_core::thread::ItemBody::ToolResult {
                        output, is_error, ..
                    } => Some(format!(
                        "{} {}",
                        if is_error { "refused" } else { "result" },
                        output.chars().take(120).collect::<String>()
                    )),
                    x100_core::thread::ItemBody::TurnStarted => Some("turn".into()),
                    x100_core::thread::ItemBody::Input {
                        kind: x100_core::thread::InputKind::StartPack,
                        text,
                        ..
                    } => Some(format!(
                        "pack(name line: {:?})",
                        text.lines().find(|l| l.starts_with("NAME"))
                    )),
                    x100_core::thread::ItemBody::Text { text } => Some(format!(
                        "said {}",
                        text.chars().take(300).collect::<String>()
                    )),
                    _ => None,
                })
                .collect();
            let tail = said.len().saturating_sub(12);
            out.push_str(&format!("  {} did: {}\n", a.name, said[tail..].join(" / ")));
            let packs: Vec<&String> = said.iter().filter(|l| l.starts_with("pack")).collect();
            out.push_str(&format!("  {} packs: {packs:?}\n", a.name));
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
        for d in s.leases() {
            if let LeaseState::Failed(f) = &d.state {
                out.push_str(&format!("connection {} failed: {f:?}\n", d.lease));
            }
        }
        let failed: Vec<_> = s.actions().filter_map(|a| a.error.clone()).collect();
        out.push_str(&format!("failed calls: {failed:#?}\n"));
        out
    }
}

pub fn branch_of(state: &ProjectState, agent: AgentId) -> String {
    let mut ours = state.branches().filter(|b| b.worker == agent);
    match (ours.next(), ours.next()) {
        (Some(b), None) => b.name.clone(),
        (None, _) => format!("x100/{agent}"),
        (Some(_), Some(_)) => panic!("{agent} has a branch for more than one task"),
    }
}

pub fn task_worktree(project: &Path, s: &ProjectState, agent: AgentId, task: TaskId) -> PathBuf {
    let run = s
        .runs()
        .filter(|r| r.run.agent == agent && r.run.task == Some(task))
        .max_by_key(|r| r.opened_at)
        .expect("the agent has a run on the task")
        .run
        .id;
    x100_store::Git::new(project.to_path_buf()).run_worktree_path(agent, run)
}

pub fn agent(state: &ProjectState, name: &str) -> AgentId {
    state
        .agents()
        .find(|a| a.name == name)
        .map(|a| a.id)
        .unwrap_or_else(|| panic!("no agent {name}"))
}

pub fn both_reports_in(s: &ProjectState, parent: TaskId, delegated: &str) -> bool {
    use x100_core::task::TaskState;
    s.task(parent)
        .is_some_and(|t| matches!(t.state, TaskState::Done(..)))
        && s.tasks().any(|t| {
            t.task.id != parent
                && t.task.title == delegated
                && matches!(t.state, TaskState::Done(..))
        })
}

pub fn quiet_but_reviewing(s: &ProjectState) -> bool {
    let reviewing = |agent: AgentId| {
        s.latest_run(agent)
            .is_some_and(|r| r.run.purpose == x100_core::run::RunPurpose::Review)
    };
    let busy: Vec<_> = s
        .leases()
        .filter(|d| {
            matches!(
                d.state,
                LeaseState::Starting | LeaseState::Running | LeaseState::Compacting
            )
        })
        .collect();
    busy.iter()
        .any(|d| d.state == LeaseState::Running && reviewing(d.run.agent))
        && busy
            .iter()
            .all(|d| d.state == LeaseState::Running && reviewing(d.run.agent))
        && s.agents()
            .filter(|a| !reviewing(a.id))
            .all(|a| a.inbox.waiting().next().is_none())
}

pub fn quiet(s: &ProjectState) -> bool {
    let waits_for_room = |a: &x100_core::fold::AgentRecord| {
        matches!(
            a.state,
            x100_core::agent::AgentState::Waiting(x100_core::agent::Waiting::ForRoom(_))
        )
    };
    !s.is_settling()
        && s.agents()
            .all(|a| a.inbox.waiting().next().is_none() || waits_for_room(a))
}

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
        ProjectEvent::Lease { event, .. } => format!("Connection.{}", event.name()),
        ProjectEvent::Task { event, .. } => format!("Task.{}", event.name()),
        ProjectEvent::Job { event, .. } => format!("Job.{}", event.name()),
        ProjectEvent::Action { event, .. } => format!("Action.{}", event.name()),
        _ => outer,
    }
}

pub fn read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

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
    let branches_of = |a: AgentId| -> Vec<(String, PathBuf)> {
        let git = x100_store::Git::new(project);
        let mut out: Vec<(String, PathBuf)> = s
            .branches()
            .filter(|b| b.worker == a)
            .map(|b| (b.name.clone(), git.run_worktree_path(a, b.run)))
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
        .agents()
        .filter(|a| !s.delegates(a.id))
        .flat_map(|a| branches_of(a.id).into_iter().map(|(b, _)| b))
        .collect();
    let mut args = vec![
        "log".to_owned(),
        "--no-merges".into(),
        "--format=committed: %s".into(),
    ];
    args.extend(mine.into_iter().map(|(b, _)| b));
    args.push("--not".into());
    args.extend(workers);
    args.push("HEAD".into());
    args.extend(
        git(project, &["rev-list", "--max-parents=0", "HEAD"])
            .lines()
            .map(str::to_owned),
    );
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    own.extend(git(project, &args).lines().map(str::to_owned));
    own
}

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
        data_dir: dir.to_path_buf(),
    }
}

fn id_bits(body: &str) -> u128 {
    body.bytes().fold(0xcbf2_9ce4_8422_2325_u128, |h, b| {
        (h ^ u128::from(b)).wrapping_mul(0x1_0000_01b3)
    }) & ((1 << 80) - 1)
}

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
