use std::path::{Path, PathBuf};
use std::time::Duration;

use x100_core::event::{DaemonEvent, Envelope, ProjectEvent, Seq};
use x100_core::id::{ProjectId, RunId};
use x100_core::party::Actor;
use x100_core::run::{Lease, View};
use x100_core::settings::DaemonSetting;
use x100_core::task_history::Series;
use x100_core::tool_usage::ToolUsage;
use x100_proto::{
    Done, ErrorCode, GetRoom, ListThreads, LogId, LogPage, MachineRoom, Page, PositionedChunk,
    ReadLog, ReadTaskSeries, ReadTaskTimes, ReadTerminal, ReadThread, ReadToolUsage, ReleaseWindow,
    RescanHarnesses, Rescanned, RpcError, SetClock, SetDaemonSetting, SetMachineCap,
    TaskThroughput, TaskTimesList, TerminalPage, ThreadList, ThreadPage, WindowReleased,
};
use x100_store::ProjectStore;

use super::{blocking, project, refused, store_error};
use crate::discover::Ask;
use crate::hub::Hub;

pub const MAX_PAGE: u32 = 1000;

pub async fn read_log(hub: &Hub, p: ReadLog) -> Result<LogPage, RpcError> {
    let (limit, newest, bound) = match p.page {
        Page::NewestFirst { before, limit } => (limit, true, before),
        Page::OldestFirst { after, limit } => (limit, false, after),
    };
    let limit = limit.min(MAX_PAGE) as usize;
    let read_err = |e| store_error(&e);
    Ok(match p.log {
        LogId::Daemon => {
            let log = hub.log.clone();
            let events = blocking(move || {
                if newest {
                    log.read_before(bound, limit)
                } else {
                    log.read_after(bound, limit)
                }
            })
            .await
            .map_err(read_err)?;
            LogPage::Daemon { events }
        }
        LogId::Project(id) => {
            let log = project(hub, id)?.log;
            let events = blocking(move || {
                if newest {
                    log.read_before(bound, limit)
                } else {
                    log.read_after(bound, limit)
                }
            })
            .await
            .map_err(read_err)?;
            LogPage::Project { events }
        }
    })
}

pub async fn task_throughput(
    hub: &Hub,
    p: TaskThroughput,
) -> Result<x100_core::task_history::throughput::Throughput, RpcError> {
    use x100_core::task_history::throughput::{Ask, Error, throughput};
    let log = project(hub, p.project)?.log;
    let ask = Ask {
        range: p.range,
        now: hub.clock.now(),
        filter: p.filter,
    };
    blocking(move || {
        let mut events = Events::new(log);
        let answer = throughput(&mut events, ask).map_err(|e| match e {
            Error::Range(e) => RpcError::new(ErrorCode::InvalidParams, e.to_string()),
            Error::Log(m) => RpcError::new(ErrorCode::Rejected, m),
        });
        events.done()?;
        answer
    })
    .await
}

pub async fn task_series(hub: &Hub, p: ReadTaskSeries) -> Result<Series, RpcError> {
    let log = project(hub, p.project)?.log;
    let ask = x100_core::task_history::Ask {
        range: p.range,
        bucket: p.bucket_ms.map(Duration::from_millis),
        until: hub.clock.now(),
        filter: p.filter,
    };
    blocking(move || {
        let mut events = Events::new(log);
        let series = x100_core::task_history::series(&mut events, ask)
            .map_err(|m| RpcError::new(ErrorCode::Rejected, m));
        events.done()?;
        series
    })
    .await
}

pub async fn task_times(hub: &Hub, p: ReadTaskTimes) -> Result<TaskTimesList, RpcError> {
    let log = project(hub, p.project)?.log;
    let now = hub.clock.now();
    blocking(move || {
        let mut events = Events::new(log);
        let tasks = x100_core::task_history::times(&mut events)
            .map_err(|m| RpcError::new(ErrorCode::Internal, m));
        events.done()?;
        Ok(TaskTimesList { tasks: tasks?, now })
    })
    .await
}

struct Events {
    log: x100_store::ProjectLog,
    page: std::vec::IntoIter<Envelope<ProjectEvent>>,
    after: Option<Seq>,
    failed: Option<RpcError>,
}

impl Events {
    fn new(log: x100_store::ProjectLog) -> Events {
        Events {
            log,
            page: Vec::new().into_iter(),
            after: None,
            failed: None,
        }
    }

    fn done(self) -> Result<(), RpcError> {
        self.failed.map_or(Ok(()), Err)
    }
}

impl Iterator for Events {
    type Item = Envelope<ProjectEvent>;

    fn next(&mut self) -> Option<Self::Item> {
        if let Some(e) = self.page.next() {
            self.after = Some(e.seq);
            return Some(e);
        }
        if self.failed.is_some() {
            return None;
        }
        match self.log.read_after(self.after, 5_000) {
            Ok(page) if page.is_empty() => None,
            Ok(page) => {
                self.page = page.into_iter();
                self.next()
            }
            Err(e) => {
                self.failed = Some(store_error(&e));
                None
            }
        }
    }
}

pub async fn list_threads(hub: &Hub, p: ListThreads) -> Result<ThreadList, RpcError> {
    let store = project(hub, p.project)?;
    let threads = blocking(move || crate::threads::list(&store, p.agent, p.task)).await?;
    Ok(ThreadList { threads })
}

pub async fn tool_usage(hub: &Hub, p: ReadToolUsage) -> Result<ToolUsage, RpcError> {
    let store = project(hub, p.project)?;
    blocking(move || crate::threads::tool_usage(&store, p.agent)).await
}

pub async fn open_needs(
    hub: &Hub,
    p: x100_proto::OpenNeeds,
) -> Result<x100_proto::NeedList, RpcError> {
    let store = project(hub, p.project)?;
    let needs = blocking(move || store.threads.open_needs())
        .await
        .map_err(|e| store_error(&e))?;
    Ok(x100_proto::NeedList { needs })
}

pub async fn list_runs(
    hub: &Hub,
    p: x100_proto::ListRuns,
) -> Result<x100_proto::RunList, RpcError> {
    let store = project(hub, p.project)?;
    let runs = blocking(move || store.log.with_state(|s| s.run_rows())).await;
    Ok(x100_proto::RunList { runs })
}

pub async fn search_threads(
    hub: &Hub,
    p: x100_proto::SearchThreads,
) -> Result<x100_proto::ThreadMatches, RpcError> {
    let store = project(hub, p.project)?;
    let redactor = hub.vault.redactor();
    let found = blocking(move || {
        store.search_threads(x100_store::thread_search::Reader::Builder, &p.filter, |s| {
            redactor.redact_str(s)
        })
    })
    .await
    .map_err(|e| store_error(&e))?;
    Ok(x100_proto::ThreadMatches {
        passages: found.passages,
        continuation: found.continuation,
        runs: found.runs,
    })
}

pub async fn read_thread(hub: &Hub, p: ReadThread) -> Result<ThreadPage, RpcError> {
    let store = project(hub, p.project)?;
    blocking(move || {
        let info = crate::threads::address_info(&store, &p.thread)?;
        let slice = crate::threads::read(&store, &p.thread, p.after, p.limit)?;
        Ok(ThreadPage { info, slice })
    })
    .await
}

pub(crate) fn terminal_of(
    hub: &Hub,
    project_id: ProjectId,
    run: RunId,
    generation: Option<u32>,
) -> Result<(ProjectStore, Lease), RpcError> {
    let store = project(hub, project_id)?;
    let found = store.log.with_state(|s| {
        let lease = match generation {
            Some(generation) => Lease { run, generation },
            None => s.run(run)?.latest()?,
        };
        s.lease(lease).map(|d| (lease, d.grant.view))
    });
    match found {
        Some((lease, View::Terminal)) => Ok((store, lease)),
        Some((lease, View::Headless)) => Err(RpcError::new(
            ErrorCode::NotFound,
            format!("lease {lease} runs headless and has no terminal"),
        )),
        None => Err(RpcError::new(
            ErrorCode::NotFound,
            match generation {
                Some(generation) => format!("run {run} has no lease generation {generation}"),
                None => format!("run {run} has no lease"),
            },
        )),
    }
}

pub async fn read_terminal(hub: &Hub, p: ReadTerminal) -> Result<TerminalPage, RpcError> {
    let (store, lease) = terminal_of(hub, p.project, p.run, p.generation)?;
    let limit = p.limit.min(MAX_PAGE) as usize;
    let rows = blocking(move || store.terminals.read(lease, p.after, limit))
        .await
        .map_err(|e| store_error(&e))?;
    Ok(TerminalPage {
        chunks: rows
            .into_iter()
            .map(|(position, chunk)| PositionedChunk { position, chunk })
            .collect(),
    })
}

pub async fn set_setting(hub: &Hub, p: SetDaemonSetting) -> Result<Done, RpcError> {
    if let Some(why) = invalid(&p.setting) {
        return Err(RpcError::new(ErrorCode::Rejected, why));
    }
    if let DaemonSetting::BuildSlotsDir(Some(dir)) = &p.setting {
        let ids: Vec<_> = hub
            .log
            .with_state(|d| d.projects().map(|(id, _)| id).collect());
        let code: Vec<PathBuf> = ids
            .into_iter()
            .filter_map(|id| {
                let store = hub.project(id)?;
                store
                    .log
                    .with_state(|p| p.project().and_then(|p| p.code_dir.clone()))
            })
            .collect();
        if let Some(why) = slots_shown_wrongly(dir, &hub.config.data_dir, &code) {
            return Err(RpcError::new(ErrorCode::Rejected, why));
        }
    }
    let order = hub.log.with_state(|d| {
        let s = d.settings();
        match &p.setting {
            DaemonSetting::NewWorkBelow(v) => *v > s.lead_and_delegators_below,
            DaemonSetting::LeadAndDelegatorsBelow(v) => *v < s.new_work_below,
            _ => false,
        }
    });
    if order {
        return Err(RpcError::new(
            ErrorCode::Rejected,
            "new work must stop at or below where the turns of the project lead and of runs that have delegated stop, so \
             the reserve is theirs",
        ));
    }
    let log = hub.log.clone();
    let sandbox = matches!(p.setting, DaemonSetting::RunWithoutSandbox(_));
    blocking(move || log.append(Actor::Builder, DaemonEvent::SettingChanged(p.setting)))
        .await
        .map_err(|e| store_error(&e))?;
    if sandbox {
        rediscover(hub).await?;
    }
    hub.orch.reconsider();
    Ok(Done {})
}

fn too_broad(dir: &Path) -> bool {
    let top = if cfg!(target_os = "macos") {
        dir.strip_prefix("/private").unwrap_or(dir)
    } else {
        dir
    };
    top.parent().is_none_or(|p| p.parent().is_none())
}

fn slots_shown_wrongly(dir: &Path, data: &Path, projects: &[PathBuf]) -> Option<String> {
    let named = dir.display();
    match std::fs::symlink_metadata(dir) {
        Err(_) => return Some(format!("the build slots' folder {named} does not exist")),
        Ok(m) if m.file_type().is_symlink() => {
            return Some(format!(
                "the build slots' folder {named} is a link: name the folder itself"
            ));
        }
        Ok(m) if !m.is_dir() => {
            return Some(format!("the build slots' folder {named} is not a folder"));
        }
        Ok(_) => {}
    }
    if dir.canonicalize().ok().as_deref() != Some(dir) {
        return Some(format!(
            "the build slots' folder {named} is reached through a link: name it as it is"
        ));
    }
    if too_broad(dir) {
        return Some(format!(
            "the build slots' folder {named} is too broad: name a folder of its own for the slots"
        ));
    }
    if dir.components().any(|c| c.as_os_str() == ".git") {
        return Some(format!(
            "the build slots' folder {named} is inside a git directory"
        ));
    }
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        let home = home.canonicalize().unwrap_or(home);
        if home.starts_with(dir) {
            return Some(format!(
                "the build slots' folder {named} would show your home to every sandbox"
            ));
        }
        if let Some(c) = x100_core::sandbox::shows_credentials(dir, &home) {
            return Some(format!(
                "the build slots' folder {named} would show {} to every sandbox",
                c.display()
            ));
        }
    }
    let own = crate::contain::builds_dir_of(data);
    let data = data.canonicalize().unwrap_or_else(|_| data.to_owned());
    if dir != own && (dir.starts_with(&data) || data.starts_with(dir)) {
        return Some(format!(
            "the build slots' folder {named} would show x100's own data to every sandbox; leave \
             it unset for x100's own"
        ));
    }
    for code in projects {
        let code = code.canonicalize().unwrap_or_else(|_| code.clone());
        if dir.starts_with(&code) || code.starts_with(dir) {
            return Some(format!(
                "the build slots' folder {named} would show the project in {} to every sandbox",
                code.display()
            ));
        }
    }
    None
}

fn invalid(setting: &DaemonSetting) -> Option<&'static str> {
    let zero = |d: &Duration| d.is_zero();
    match setting {
        DaemonSetting::RetireAfterAge(d)
        | DaemonSetting::StallTimeout(d)
        | DaemonSetting::DefaultWaitDeadline(d)
        | DaemonSetting::LastTurnLimit(d)
        | DaemonSetting::CoolOff(d)
        | DaemonSetting::StuckReviewAfter(d)
        | DaemonSetting::StuckConnectionAfter(d)
        | DaemonSetting::StuckRenudgeAfter(d)
            if zero(d) =>
        {
            Some("a duration must be above zero")
        }
        DaemonSetting::LimitFallback(d) if zero(d) => Some("a duration must be above zero"),
        DaemonSetting::NewWorkBelow(p) | DaemonSetting::LeadAndDelegatorsBelow(p)
            if p.value() < 50 =>
        {
            Some("a usage threshold below half a window would leave most of it unused")
        }
        DaemonSetting::RetireAfterTasks(0)
        | DaemonSetting::TurnsWithoutProgress(0)
        | DaemonSetting::TerminalConnectionsPerLogin(0) => Some("a count must be above zero"),
        DaemonSetting::SandboxPrograms(paths) if paths.iter().any(|p| !p.is_absolute()) => {
            Some("a program's path must be absolute")
        }
        DaemonSetting::BuildSlotsDir(Some(dir)) if !dir.is_absolute() => {
            Some("the build slots' folder must be an absolute path")
        }
        DaemonSetting::DecisionThreshold(p) if !(50..=95).contains(&p.value()) => {
            Some("the confidence threshold must be from 50 to 95 percent")
        }
        DaemonSetting::DecisionModels(_) => Some(
            "configure a decision model with decision_model.connect, .disconnect or .set_enabled",
        ),
        DaemonSetting::Homebox(_) | DaemonSetting::GitHub(_) | DaemonSetting::GitLab(_) => Some(
            "connect or disconnect an integration with integrations.connect_homebox, \
             .connect_github, .connect_gitlab or .disconnect",
        ),
        DaemonSetting::Gateway(_) => Some("the gateway is set with gateway.set"),
        DaemonSetting::HarnessAccounts(_) => {
            Some("connect or disconnect a provider account with harnesses.connect or .disconnect")
        }
        _ => None,
    }
}

pub async fn set_clock(hub: &Hub, p: SetClock) -> Result<Done, RpcError> {
    let fake = hub.config.fake_clock.as_ref().ok_or_else(|| {
        RpcError::new(
            ErrorCode::WrongState,
            "the daemon runs on the real clock: start it with --fake-clock to move time",
        )
    })?;
    fake.set(p.at)
        .map_err(|e| RpcError::new(ErrorCode::Rejected, e.to_string()))?;
    let job_error = |e: x100_jobs::Error| RpcError::new(ErrorCode::Internal, e.to_string());
    for (id, jobs) in hub.schedulers() {
        let fired = blocking(move || {
            let mut fired = Vec::new();
            jobs.fire_due(|f| fired.push(f)).map(|()| fired)
        })
        .await
        .map_err(job_error)?;
        for f in fired {
            hub.orch.job_fired(id, f.job, f.at).await.map_err(refused)?;
        }
    }
    let jobs = hub.daemon_jobs();
    let fired = blocking(move || {
        let mut fired = Vec::new();
        jobs.fire_due(|f| fired.push(f)).map(|()| fired)
    })
    .await
    .map_err(job_error)?;
    for f in fired {
        hub.orch.daemon_job_fired(f.job).await;
    }
    hub.orch.retry_blocked().await;
    Ok(Done {})
}

pub async fn set_cap(hub: &Hub, p: SetMachineCap) -> Result<Done, RpcError> {
    if hub
        .log
        .with_state(|d| d.machines().all(|m| m.id != p.machine))
    {
        return Err(RpcError::new(
            ErrorCode::NotFound,
            format!("no machine {}", p.machine),
        ));
    }
    let log = hub.log.clone();
    let event = DaemonEvent::MachineCapSet {
        machine: p.machine,
        cap: p.cap,
    };
    blocking(move || log.append(Actor::Builder, event))
        .await
        .map_err(|e| store_error(&e))?;
    hub.orch.reconsider();
    Ok(Done {})
}

pub fn room(hub: &Hub, _: GetRoom) -> MachineRoom {
    let (room, live) = hub.orch.room();
    MachineRoom {
        machine: hub.orch.machine(),
        room,
        live,
    }
}

pub async fn rescan(hub: &Hub, _: RescanHarnesses) -> Result<Rescanned, RpcError> {
    let harnesses = rediscover(hub).await?;
    if harnesses.is_empty() {
        let why = match hub.orch.no_sandbox() {
            Some(why) => format!(
                "no harness can be used: no sandbox can be made on this machine ({why}), and \
                 run_without_sandbox is off"
            ),
            None => "no harness was found on this machine".into(),
        };
        return Err(RpcError::new(ErrorCode::Unavailable, why));
    }
    Ok(Rescanned { harnesses })
}

pub async fn release_window(hub: &Hub, p: ReleaseWindow) -> Result<WindowReleased, RpcError> {
    let now = hub.clock.now();
    let released = hub
        .log
        .with_state(|d| x100_router::release(d, &p.account, &p.window, now));
    let (event, released) = match released {
        Ok(r) => r,
        Err(x100_router::NotHeld::Unknown) => {
            return Err(RpcError::new(
                ErrorCode::NotFound,
                "the account has no window of that name",
            ));
        }
        Err(x100_router::NotHeld::Free) => {
            return Err(RpcError::new(
                ErrorCode::WrongState,
                "the window holds no work back",
            ));
        }
    };
    let log = hub.log.clone();
    blocking(move || log.append(Actor::Builder, event))
        .await
        .map_err(|e| store_error(&e))?;
    hub.orch.reconsider();
    Ok(WindowReleased {
        used: released.used,
        resets_at: released.resets_at,
        limit: released.limit,
    })
}

pub(crate) async fn rediscover(hub: &Hub) -> Result<Vec<x100_core::id::HarnessId>, RpcError> {
    let (mut harnesses, _) = ask_harnesses(hub, Ask::ALL_AGAIN).await?;
    harnesses.sort();
    Ok(harnesses)
}

pub(crate) async fn ask_harnesses(
    hub: &Hub,
    ask: Ask,
) -> Result<(Vec<x100_core::id::HarnessId>, bool), RpcError> {
    let (config, log, desk) = (hub.config.clone(), hub.log.clone(), hub.desk.clone());
    let stopping = hub.stopping();
    let no_sandbox = hub.check_sandbox_again().await;
    let found = blocking(move || {
        let given_up = || *stopping.borrow();
        crate::discover::discover_asking(&config, &log, desk, no_sandbox.as_deref(), ask, &given_up)
    })
    .await
    .map_err(|e| RpcError::new(ErrorCode::Internal, e.to_string()))?;
    let harnesses = found.harnesses.keys().copied().collect();
    hub.orch.set_harnesses(found.harnesses, found.programs);
    Ok((harnesses, found.silent.is_empty()))
}
