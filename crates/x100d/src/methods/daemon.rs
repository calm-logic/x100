use std::path::{Path, PathBuf};
use std::time::Duration;

use x100_core::driver::View;
use x100_core::event::DaemonEvent;
use x100_core::id::{DriverId, ProjectId};
use x100_core::party::Actor;
use x100_core::settings::DaemonSetting;
use x100_proto::{
    Done, ErrorCode, GetRoom, LogId, LogPage, MachineRoom, Page, PositionedChunk, PositionedEntry,
    ReadLog, ReadTerminal, ReadTranscript, RescanHarnesses, Rescanned, RpcError, SetClock,
    SetDaemonSetting, SetMachineCap, TerminalPage, TranscriptPage, TryHarnessAgain,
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
    if let DaemonSetting::BuildSlotsDir(Some(dir)) = &p.setting
        && let Some(why) = slots_shown_wrongly(dir, &hub.config.data_dir)
    {
        return Err(RpcError::new(ErrorCode::Rejected, why));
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

/// Why the build slots' folder, which every sandbox shows read-only, may not be `dir`: one that
/// holds or is inside a credential location of the builder's, or x100's own data folder or a
/// folder holding it. Its own `sb/builds` is allowed, since that is where the slots are made.
fn slots_shown_wrongly(dir: &Path, data: &Path) -> Option<String> {
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from)
        && let Some(c) = x100_core::sandbox::shows_credentials(dir, &home)
    {
        return Some(format!(
            "the build slots' folder would show {} to every sandbox",
            c.display()
        ));
    }
    let own = crate::contain::builds_dir_of(data);
    (dir != own && (dir.starts_with(data) || data.starts_with(dir))).then(|| {
        "the build slots' folder would show x100's own data to every sandbox; leave it unset          for x100's own"
            .to_owned()
    })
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
        DaemonSetting::Homebox(_) | DaemonSetting::GitHub(_) => Some(
            "connect or disconnect an integration with integrations.connect_homebox, \
             .connect_github or .disconnect",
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

pub async fn try_again(hub: &Hub, p: TryHarnessAgain) -> Result<Done, RpcError> {
    let harness = p.harness;
    let (known, blocked) = hub.log.with_state(|d| {
        (
            d.harness(harness).is_some(),
            d.is_blocked(harness).is_some(),
        )
    });
    if !known {
        return Err(RpcError::new(ErrorCode::NotFound, "no such harness"));
    }
    if !blocked {
        return Err(RpcError::new(
            ErrorCode::WrongState,
            "the harness is not blocked",
        ));
    }
    let log = hub.log.clone();
    blocking(move || log.append(Actor::Builder, DaemonEvent::HarnessUnblocked { harness }))
        .await
        .map_err(|e| store_error(&e))?;
    hub.orch.reconsider();
    Ok(Done {})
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
