use std::path::{Path, PathBuf};
use std::time::Duration;

use x100_core::driver::View;
use x100_core::event::{DaemonEvent, Envelope, ProjectEvent, Seq};
use x100_core::id::{DriverId, ProjectId};
use x100_core::party::Actor;
use x100_core::settings::DaemonSetting;
use x100_core::task_history::Series;
use x100_proto::{
    Done, ErrorCode, GetRoom, ListThreads, LogId, LogPage, MachineRoom, Page, PositionedChunk,
    PositionedEntry, ReadLog, ReadTaskSeries, ReadTaskTimes, ReadTerminal, ReadThread,
    ReadTranscript, ReleaseWindow, RescanHarnesses, Rescanned, RpcError, SetClock,
    SetDaemonSetting, SetMachineCap, TaskThroughput, TaskTimesList, TerminalPage, ThreadList,
    ThreadPage, TranscriptPage, WindowReleased,
};
use x100_store::ProjectStore;

use super::{blocking, project, refused, store_error};
use crate::hub::Hub;

/// The most a page holds, whatever the client asks for.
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

/// `tasks.throughput`: the project's task throughput, by replaying its log on a blocking thread
/// as `tasks.series` does.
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

/// `tasks.series`: tasks over time, by replaying the project's log on a blocking thread.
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

/// `tasks.times`: each task's times, by replaying the project's log on a blocking thread.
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

/// A project's whole log in order, read a page at a time so a long log is never held at once.
/// A read that fails ends it, and [`Events::done`] says so.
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

pub async fn search_threads(
    hub: &Hub,
    p: x100_proto::SearchThreads,
) -> Result<x100_proto::ThreadMatches, RpcError> {
    let store = project(hub, p.project)?;
    let redactor = hub.vault.redactor();
    let passages = blocking(move || {
        store.search_threads(x100_store::thread_search::Reader::Builder, &p.filter, |s| {
            redactor.redact_str(s)
        })
    })
    .await
    .map_err(|e| store_error(&e))?;
    Ok(x100_proto::ThreadMatches { passages })
}

pub async fn read_thread(hub: &Hub, p: ReadThread) -> Result<ThreadPage, RpcError> {
    let store = project(hub, p.project)?;
    blocking(move || {
        // The header first: a thread that is not there is not found, however it is asked for.
        let info = crate::threads::info(&store, &p.thread)?;
        let slice = crate::threads::read(&store, &p.thread, p.after, p.limit)?;
        Ok(ThreadPage { info, slice })
    })
    .await
}

pub async fn read_transcript(hub: &Hub, p: ReadTranscript) -> Result<TranscriptPage, RpcError> {
    let store = project(hub, p.project)?;
    if store.log.with_state(|s| s.agent(p.agent).is_none()) {
        return Err(RpcError::new(
            ErrorCode::NotFound,
            format!("no agent {}", p.agent),
        ));
    }
    let limit = p.limit.min(MAX_PAGE) as usize;
    let rows = blocking(move || store.transcripts.read(p.agent, p.after, limit))
        .await
        .map_err(|e| store_error(&e))?;
    Ok(TranscriptPage {
        entries: rows
            .into_iter()
            .map(|(position, entry)| PositionedEntry { position, entry })
            .collect(),
    })
}

/// The store of a driver that has a terminal of its own. Any other driver is `not_found`, as the
/// protocol says of a headless one.
pub(crate) fn terminal_of(
    hub: &Hub,
    project_id: ProjectId,
    driver: DriverId,
) -> Result<ProjectStore, RpcError> {
    let store = project(hub, project_id)?;
    match store
        .log
        .with_state(|s| s.driver(driver).map(|d| d.driver.view))
    {
        Some(View::Terminal) => Ok(store),
        Some(View::Headless) => Err(RpcError::new(
            ErrorCode::NotFound,
            format!("driver {driver} runs headless and has no terminal"),
        )),
        None => Err(RpcError::new(
            ErrorCode::NotFound,
            format!("no driver {driver}"),
        )),
    }
}

pub async fn read_terminal(hub: &Hub, p: ReadTerminal) -> Result<TerminalPage, RpcError> {
    let store = terminal_of(hub, p.project, p.driver)?;
    let limit = p.limit.min(MAX_PAGE) as usize;
    let rows = blocking(move || store.terminals.read(p.driver, p.after, limit))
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
            DaemonSetting::NewWorkBelow(v) => *v > s.chief_and_leads_below,
            DaemonSetting::ChiefAndLeadsBelow(v) => *v < s.new_work_below,
            _ => false,
        }
    });
    if order {
        return Err(RpcError::new(
            ErrorCode::Rejected,
            "new work must stop at or below where the chief's and the leads' turns stop, so the \
             reserve is theirs",
        ));
    }
    let log = hub.log.clone();
    let sandbox = matches!(p.setting, DaemonSetting::RunWithoutSandbox(_));
    blocking(move || log.append(Actor::Builder, DaemonEvent::SettingChanged(p.setting)))
        .await
        .map_err(|e| store_error(&e))?;
    // Whether drivers may run without a sandbox decides which harnesses can be used here.
    if sandbox {
        rediscover(hub).await?;
    }
    // A higher cap per login lets agents waiting for a driver try again.
    hub.orch.reconsider();
    Ok(Done {})
}

/// Why the build slots' folder may not be `dir`. Its slot files are shown read-only to every
/// sandbox, so it must be a real folder of its own, reached by no link; no broad tree such as
/// `/`, a folder at the top of it, the home or one holding it; nothing in a `.git`; not one that
/// holds or is inside a credential location of the builder's, x100's data (but its own
/// `sb/builds`) or a project's folder, its worktrees among it.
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
    if dir.parent().is_none_or(|p| p.parent().is_none()) {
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

/// A threshold of zero would stop a driver the moment it started or keep one forever.
fn invalid(setting: &DaemonSetting) -> Option<&'static str> {
    let zero = |d: &Duration| d.is_zero();
    match setting {
        DaemonSetting::RetireAfterAge(d)
        | DaemonSetting::StallTimeout(d)
        | DaemonSetting::DefaultWaitDeadline(d)
        | DaemonSetting::LastTurnLimit(d)
        | DaemonSetting::CoolOff(d)
        | DaemonSetting::StuckReviewAfter(d)
        | DaemonSetting::StuckQueueAfter(d)
        | DaemonSetting::StuckDriverAfter(d)
        | DaemonSetting::StuckRenudgeAfter(d)
            if zero(d) =>
        {
            Some("a duration must be above zero")
        }
        DaemonSetting::LimitFallback(d) if zero(d) => Some("a duration must be above zero"),
        DaemonSetting::NewWorkBelow(p) | DaemonSetting::ChiefAndLeadsBelow(p) if p.value() < 50 => {
            Some("a usage threshold below half a window would leave most of it unused")
        }
        DaemonSetting::RetireAfterTasks(0)
        | DaemonSetting::TurnsWithoutProgress(0)
        | DaemonSetting::TerminalDriversPerLogin(0) => Some("a count must be above zero"),
        DaemonSetting::SandboxPrograms(paths) if paths.iter().any(|p| !p.is_absolute()) => {
            Some("a program's path must be absolute")
        }
        DaemonSetting::BuildSlotsDir(Some(dir)) if !dir.is_absolute() => {
            Some("the build slots' folder must be an absolute path")
        }
        // Under half, the model's answer is more likely wrong than right, so the threshold would
        // not mean "sure". Above 95, nearly every answer is raised, which for a write is the same
        // as having no decision model.
        DaemonSetting::DecisionThreshold(p) if !(50..=95).contains(&p.value()) => {
            Some("the confidence threshold must be from 50 to 95 percent")
        }
        // Its key goes into the vault with it, scoped to its host, so it has methods of its own.
        DaemonSetting::DecisionModel(_) | DaemonSetting::DecisionModels(_) => Some(
            "configure a decision model with decision_model.connect, .disconnect or .set_enabled",
        ),
        DaemonSetting::Homebox(_) | DaemonSetting::GitHub(_) | DaemonSetting::GitLab(_) => Some(
            "connect or disconnect an integration with integrations.connect_homebox, \
             .connect_github, .connect_gitlab or .disconnect",
        ),
        DaemonSetting::HarnessAccounts(_) => {
            Some("connect or disconnect a provider account with harnesses.connect or .disconnect")
        }
        _ => None,
    }
}

/// Moves the fake clock, then fires what fell due and waits for the orchestrator to act on each,
/// as the job clocks do on the real clock, so the caller sees the reaction once this answers.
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
    // The daemon's own jobs: cool-offs ending, which agents waiting for a driver may be waiting on.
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
    // Blocked harnesses whose tries fell due, as the daemon's own tick finds them on the real
    // clock.
    hub.orch.retry_blocked().await;
    Ok(Done {})
}

/// A machine's cap on live drivers. Lowering it stops no driver; raising it lets agents waiting
/// for room try again.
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

/// Looks for harnesses again, records what changed, and lets the router use what was found.
pub async fn rescan(hub: &Hub, _: RescanHarnesses) -> Result<Rescanned, RpcError> {
    let harnesses = rediscover(hub).await?;
    if harnesses.is_empty() {
        let why = match &hub.no_sandbox {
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

/// The builder ends a usage window's hold that x100 set wrongly. The release is the builder's
/// in the daemon's log, and the reply says what the window held, its limit's words included.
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

pub(super) async fn rediscover(hub: &Hub) -> Result<Vec<x100_core::id::HarnessId>, RpcError> {
    let (config, log, desk) = (hub.config.clone(), hub.log.clone(), hub.desk.clone());
    let no_sandbox = hub.no_sandbox.clone();
    let found = blocking(move || {
        crate::discover::discover_with_refresh(&config, &log, desk, no_sandbox.as_deref(), true)
    })
    .await
    .map_err(|e| RpcError::new(ErrorCode::Internal, e.to_string()))?;
    let mut harnesses: Vec<_> = found.harnesses.keys().copied().collect();
    harnesses.sort();
    hub.orch.set_harnesses(found.harnesses, found.programs);
    Ok(harnesses)
}
