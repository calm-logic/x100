mod computers;
mod config;
mod conn;
mod contain;
mod defaults;
mod discover;
mod error;
mod gateway;
mod hub;
mod inherited;
mod methods;
mod relay;
mod terminal;
mod threads;
mod upgrade;
mod vault;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio::net::UnixListener;
use tokio::sync::watch;
use tokio::task::JoinSet;
use x100_core::time::Clock;
use x100_orch::{Containment, Desk, Orchestrator, ProcessRegistry, ToolServer};
use x100_store::{ProjectLog, ProjectStore, open_daemon_log};

pub use config::{
    CLAUDE_BASE_URL_ENV, CLAUDE_LOGIN_ENV, CODEX_BASE_URL_ENV, CODEX_LOGIN_ENV, Config,
    DATA_DIR_ENV, DOCKER_ENV, FAKE_PROGRAM_ENV, GH_ENV, GIT_BASE_ENV, GITHUB_CLIENT_ID_ENV,
    GLAB_ENV, LAG_AFTER, MAX_LINE, NO_KEYCHAIN_ENV, ORCHESTRATE_HELPER_ENV, PROJECTS_ROOT_ENV,
    PROXY_RESOLVE_ENV, PROXY_UPSTREAM_CA_ENV, QUEUE_CAPACITY, SANDBOX_ENV, SANDBOX_HELPER_ENV,
    SCRIPTS_ENV, SSH_PROGRAMS_ENV, SandboxKind, default_data_dir,
};
pub use error::Error;
pub use inherited::keep_open_files_from_children;
pub use relay::relay;
pub use terminal::left_behind;
pub use upgrade::restart_command;

use hub::Hub;

pub struct Daemon {
    hub: Arc<Hub>,
    tools: ToolServer,
    listener: UnixListener,
    socket: PathBuf,
    pid_file: PathBuf,
    stop: watch::Sender<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    Stopped,
    Upgrade(PathBuf),
}

const HANDOVER: Duration = Duration::from_secs(30);
const SILENT_ASKED_AGAIN: [Duration; 6] = [
    Duration::from_secs(5),
    Duration::from_secs(15),
    Duration::from_secs(60),
    Duration::from_secs(5 * 60),
    Duration::from_secs(15 * 60),
    Duration::from_secs(60 * 60),
];
const LONGEST_SANDBOX_RECHECK: Duration = Duration::from_secs(60 * 60);

#[derive(Clone)]
pub struct Stop(watch::Sender<bool>);

impl Stop {
    pub fn now(&self) {
        let _ = self.0.send(true);
    }
}

#[derive(Clone)]
pub struct Handle(Arc<Hub>);

impl Handle {
    pub fn project_log(&self, id: x100_core::id::ProjectId) -> Option<ProjectLog> {
        self.0.project(id).map(|s| s.log)
    }

    pub fn project_store(&self, id: x100_core::id::ProjectId) -> Option<x100_store::ProjectStore> {
        self.0.project(id)
    }

    pub fn scheduler(
        &self,
        id: x100_core::id::ProjectId,
    ) -> Option<x100_jobs::Scheduler<x100_core::fold::ProjectState>> {
        self.0.scheduler(id)
    }
}

fn ssh(config: &Config) -> Result<x100_remote::Ssh, String> {
    let ssh = x100_remote::Ssh::open(&config.data_dir).map_err(|e| e.to_string())?;
    Ok(match &config.ssh_programs {
        Some(folder) => ssh.with_programs(x100_remote::Programs::in_folder(folder)),
        None => ssh,
    })
}

async fn recheck_sandbox(hub: Arc<Hub>) {
    let mut pause = hub.config.sandbox_recheck;
    while hub.orch.no_sandbox().is_some() {
        tokio::time::sleep(pause).await;
        pause = (pause * 2).min(LONGEST_SANDBOX_RECHECK);
        if hub.check_sandbox_again().await.is_none()
            && let Err(e) = methods::daemon::rediscover(&hub).await
        {
            eprintln!("x100d: looking for agent programs again: {}", e.message);
        }
    }
}

async fn ask_the_silent_again(hub: Arc<Hub>) {
    for pause in SILENT_ASKED_AGAIN {
        tokio::time::sleep(pause).await;
        match methods::daemon::ask_harnesses(&hub, discover::Ask::THE_SILENT_PATIENTLY).await {
            Ok((_, true)) => {
                eprintln!("x100d: every agent program has said which models it offers");
                return;
            }
            Ok((_, false)) => {}
            Err(e) => eprintln!(
                "x100d: asking agent programs for their models: {}",
                e.message
            ),
        }
    }
}

impl Daemon {
    pub async fn start(config: Config) -> Result<Daemon, Error> {
        std::fs::create_dir_all(&config.data_dir)?;
        let clock = Arc::clone(&config.clock);
        let handover = config
            .upgraded_from
            .as_ref()
            .map(|_| std::time::Instant::now() + HANDOVER);
        let log = loop {
            match open_daemon_log(&config.data_dir, Arc::clone(&clock)) {
                Ok(log) => break log,
                Err(x100_store::Error::Locked(_))
                    if handover.is_some_and(|until| std::time::Instant::now() < until) =>
                {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                Err(x100_store::Error::Locked(_)) => {
                    return Err(Error::AlreadyRunning(config.data_dir.clone()));
                }
                Err(other) => return Err(Error::Store(other)),
            }
        };
        if log.last().is_none() {
            log.append(
                x100_core::party::Actor::Daemon,
                x100_core::event::DaemonEvent::SettingChanged(
                    x100_core::settings::DaemonSetting::DiskFloor(
                        x100_core::settings::NEW_DAEMON_DISK_FLOOR,
                    ),
                ),
            )
            .map_err(Error::Store)?;
        }

        let (processes, reaped) =
            ProcessRegistry::open_and_reap(config.data_dir.join("connections.json"))?;
        for r in reaped {
            eprintln!(
                "x100d: stopped connection {}, left running by a daemon that died (pid {})",
                r.lease, r.pid
            );
        }

        let settings_log = log.clone();
        let root = config.projects_root.clone();
        let settings: x100_orch::Settings = Arc::new(move || {
            let mut s = settings_log.with_state(|s| s.settings().clone());
            s.projects_root.get_or_insert_with(|| root.clone());
            s
        });
        let vault_config = config.clone();
        let opened = tokio::task::spawn_blocking(move || vault::open(&vault_config))
            .await
            .expect("opening the vault panicked")?;
        let (vault_handle, check_log) = (opened.vault.clone(), log.clone());
        tokio::task::spawn_blocking(move || vault::reconcile(&vault_handle, &check_log))
            .await
            .expect("checking the vault panicked")?;
        contain::install_orchestrate_helper(&config);
        let backend = contain::first_backend(&config).await;
        let no_sandbox = backend.as_ref().err().cloned();
        if let Some(why) = &no_sandbox {
            eprintln!("x100d: no sandbox can be made on this machine: {why}");
        }

        let desk = Desk::new(Arc::clone(&settings), opened.vault.redactor());
        let integrations = Arc::new(x100_integrations::Integrations::new(
            opened.proxy.clone(),
            Arc::new(x100_integrations::homebox::local::Docker {
                program: config.docker.clone(),
            }),
            Arc::new(x100_integrations::github::Gh {
                program: config.gh.clone(),
                git_base: config.github_git_base.clone(),
            }),
            x100_integrations::Timing::default(),
            config.github_client_id.clone(),
        ));
        desk.attach_integrations(Arc::clone(&integrations));
        desk.attach_recorder(Arc::new(x100_recorder::Chromium::default()));
        let tools = ToolServer::start(Arc::clone(&desk)).await?;
        let found = discover::discover(&config, &log, desk.clone(), no_sandbox.as_deref())?;
        let some_were_silent = !found.silent.is_empty();
        let rescan_tools = Arc::clone(&desk);
        let daemon_jobs = x100_jobs::Scheduler::new(log.clone(), Arc::clone(&clock));
        let builds = contain::build_shim(&config, settings().build_slots);
        let (toolchain, unprepared) = contain::shared_toolchain();
        let orch = Orchestrator::new(x100_orch::Config {
            clock: Arc::clone(&clock),
            harnesses: found.harnesses,
            machine: found.machine,
            daemon: log.clone(),
            daemon_jobs: daemon_jobs.clone(),
            settings,
            processes: Arc::new(processes),
            desk,
            containment: Containment {
                backend,
                dir: contain::dir(&config),
                tag: contain::tag(&config),
                programs: found.programs,
                toolchain,
                builds,
                proxy: Some((opened.proxy.clone(), opened.certificate.clone())),
                private: x100_orch::Private(vec![(config.data_dir.clone(), "x100's own data")]),
                data_dir: config.data_dir.clone(),
            },
            redactor: opened.vault.redactor(),
            serial: config.fake_clock.is_some(),
            room: x100_orch::measure_room(vec![
                config.data_dir.clone(),
                config.projects_root.clone(),
            ]),
            room_recheck: std::time::Duration::from_secs(30),
            wait_hold: config.wait_hold,
            data_dir: config.data_dir.clone(),
            machines: x100_orch::Machines::new(ssh(&config)),
        });
        opened.proxy.admit_with(orch.admission());
        if let Some((node, dir, browsers)) = unprepared.filter(|_| config.scripts_dir.is_none()) {
            let orch = orch.clone();
            tokio::task::spawn_blocking(move || {
                eprintln!(
                    "x100d: installing Playwright {} and its Chromium for sandboxes",
                    x100_sandbox::toolchain::PLAYWRIGHT
                );
                match contain::prepare_shared_toolchain(node, &dir, &browsers) {
                    Ok(toolchain) => orch.set_toolchain(toolchain),
                    Err(e) => eprintln!(
                        "x100d: sandboxes have no Playwright, since installing it failed: {e}"
                    ),
                }
            });
        }
        let reports = vault::drain(opened.reports, orch.clone());
        let (stop, _) = watch::channel(false);
        let hub = Arc::new(Hub::new(
            config.clone(),
            log,
            orch,
            rescan_tools,
            daemon_jobs,
            opened.vault,
            integrations,
            stop.clone(),
        ));
        hub.keep(reports);

        let projects: Vec<_> = hub
            .log
            .with_state(|d| d.projects().map(|(id, _)| id).collect());
        for id in projects {
            let store = ProjectStore::open(
                &x100_store::project_dir(&config.data_dir, id),
                Arc::clone(&clock),
            )?;
            if store.log.last().is_none() {
                continue;
            }
            let clean = hub.vault.redactor();
            store.set_redactor(move |s| clean.redact_str(s));
            x100_orch::recover(&store, &*clock)?;
            hub.open_project(id, store.clone());
            hub.start_project(id, store);
        }
        hub.start_daemon_jobs();
        hub.keep(tokio::spawn(recheck_sandbox(Arc::clone(&hub))));
        if some_were_silent {
            hub.keep(tokio::spawn(ask_the_silent_again(Arc::clone(&hub))));
        }
        hub.keep(tokio::spawn(upgrade::watch(Arc::clone(&hub))));

        if let Some(from) = config.upgraded_from.clone() {
            upgrade::started(&hub, from).await;
        }
        let socket = config.socket_path();
        let _ = std::fs::remove_file(&socket);
        let listener = UnixListener::bind(&socket)?;
        let pid_file = config.data_dir.join("x100d.pid");
        std::fs::write(&pid_file, std::process::id().to_string())?;
        Ok(Daemon {
            hub,
            tools,
            listener,
            socket,
            pid_file,
            stop,
        })
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket
    }

    pub fn tools_url(&self) -> &str {
        self.tools.url()
    }

    pub fn stop_handle(&self) -> Stop {
        Stop(self.stop.clone())
    }

    pub fn handle(&self) -> Handle {
        Handle(Arc::clone(&self.hub))
    }

    pub fn clock(&self) -> Arc<dyn Clock> {
        Arc::clone(&self.hub.clock)
    }

    pub async fn run(self) -> Ended {
        let reaching = computers::Reaching(Arc::downgrade(&self.hub));
        self.hub.desk.attach_computers(Arc::new(reaching));
        gateway::apply(&self.hub).await;
        let mut conns = JoinSet::new();
        let mut stop = self.stop.subscribe();
        loop {
            tokio::select! {
                biased;
                _ = stop.changed() => break,
                accepted = self.listener.accept() => match accepted {
                    Ok((stream, _)) => {
                        conns.spawn(conn::serve(Arc::clone(&self.hub), stream, self.stop.subscribe()));
                    }
                    Err(e) => eprintln!("x100d: could not accept a connection: {e}"),
                },
                Some(_) = conns.join_next(), if !conns.is_empty() => {}
            }
        }
        drop(self.listener);
        let local = tokio::time::timeout(Duration::from_secs(3), async {
            while conns.join_next().await.is_some() {}
        });
        let _ = tokio::join!(local, gateway::stop(&self.hub));
        conns.abort_all();
        self.hub.orch.shutdown().await;
        self.tools.stop().await;
        self.hub.stop_tasks();
        let _ = std::fs::remove_file(&self.socket);
        let _ = std::fs::remove_file(&self.pid_file);
        match self.hub.upgrading() {
            Some(program) => Ended::Upgrade(program),
            None => Ended::Stopped,
        }
    }
}
