use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use nix::errno::Errno;
use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use x100_core::after_merge::{AfterMerge, AfterMergeOutcome, AfterMergeStart};
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::git::CommitId;
use x100_core::id::JobId;
use x100_core::inbox::InboxItem;
use x100_core::job::{Job, JobState, ProjectJob, ProjectRoutine, Schedule};
use x100_core::party::Actor;
use x100_core::review::{OUTPUT_BYTES, OUTPUT_LINES, tail};
use x100_core::time::{Clock, Timestamp};

use crate::Shared;
use crate::command_sandbox::{Contained, Ran, export, in_sandbox, short};
use crate::ctx::{Events, ProjectCtx};
use crate::ids::new_id;
use crate::settle::deliver;
use crate::store::blocking;

const DIR: &str = "after-merge";
const OUTPUT: &str = "output.log";
const PID: &str = "pid";
const STATUS: &str = "status";
const POLL: Duration = Duration::from_millis(100);
const TOLD_LINES: usize = 60;
const TOLD_BYTES: usize = 4 * 1024;
const READ_END: usize = 4 * OUTPUT_BYTES;

const WRAPPER: &str = r#"echo $$ > "$2/pid.part" && mv "$2/pid.part" "$2/pid" || exit 125
/bin/sh -c "$1" > "$2/output.log" 2>&1 < /dev/null
echo $? > "$2/status.part" && mv "$2/status.part" "$2/status""#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Run {
    pub start: AfterMergeStart,
    pub at: Timestamp,
}

impl Run {
    pub fn of(s: &ProjectState) -> Option<Run> {
        let (start, at) = s.project()?.after_merge.running.clone()?;
        Some(Run { start, at })
    }

    fn dir(&self, ctx: &ProjectCtx) -> PathBuf {
        ctx.store.dir.join(DIR).join(format!(
            "{}-{}",
            self.at.as_millis(),
            short(&self.start.commit.0)
        ))
    }
}

fn start_of(setting: &AfterMerge, commit: CommitId, by_hand: bool) -> AfterMergeStart {
    AfterMergeStart {
        commit,
        command: setting.command.clone(),
        on_host: setting.on_host,
        timeout: setting.timeout,
        by_hand,
    }
}

pub(crate) fn kick(
    s: &ProjectState,
    clock: &dyn Clock,
    covered_pair: Option<&(CommitId, CommitId)>,
) -> Events {
    let Some(p) = s.project() else {
        return Vec::new();
    };
    let due = p
        .after_merge
        .due_unless(|m, c| covered_pair.is_some_and(|(cm, cc)| cm == m && cc == c));
    let (Some(setting), None, Some((commit, merged))) =
        (&p.settings.after_merge, &p.after_merge.running, due)
    else {
        return Vec::new();
    };
    let quiet = *merged + setting.quiet_for;
    if clock.now() >= quiet {
        let start = start_of(setting, commit.clone(), false);
        return vec![(Actor::Daemon, ProjectEvent::AfterMergeStarted(start))];
    }
    let looking = s.jobs().any(|j| {
        j.job.does == ProjectJob::Routine(ProjectRoutine::AfterMerge)
            && matches!(j.state, JobState::Scheduled { due, .. } if due <= quiet)
    });
    if looking {
        return Vec::new();
    }
    vec![(
        Actor::Daemon,
        ProjectEvent::JobScheduled(Job {
            id: new_id(clock, JobId::new),
            when: Schedule::Once { at: quiet },
            does: ProjectJob::Routine(ProjectRoutine::AfterMerge),
        }),
    )]
}

pub(crate) fn by_hand(s: &ProjectState, commit: CommitId) -> Result<Events, String> {
    let p = s.project().ok_or("the project is not there")?;
    let setting = p
        .settings
        .after_merge
        .as_ref()
        .ok_or("the project has no after-merge command")?;
    if let Some((run, _)) = &p.after_merge.running {
        return Err(format!(
            "a run is under way already, of {}",
            short_commit(&run.commit)
        ));
    }
    let start = start_of(setting, commit, true);
    Ok(vec![(
        Actor::Daemon,
        ProjectEvent::AfterMergeStarted(start),
    )])
}

fn short_commit(c: &CommitId) -> &str {
    &c.0[..c.0.len().min(12)]
}

pub(crate) async fn carry(shared: Arc<Shared>, ctx: Arc<ProjectCtx>, run: Run, just_merged: bool) {
    let dir = run.dir(&ctx);
    let (outcome, ending) = match (run.start.on_host, just_merged) {
        (true, _) => (host(&shared, &ctx, &run, &dir, just_merged).await, None),
        (false, true) => sandboxed(&shared, &ctx, &run, &dir).await,
        (false, false) => (
            AfterMergeOutcome::Lost {
                why: "the daemon stopped while it ran in its sandbox".into(),
            },
            None,
        ),
    };
    let output = {
        let (dir, redactor) = (dir.clone(), shared.redactor.clone());
        tokio::task::spawn_blocking(move || redacted_end(&dir.join(OUTPUT), &redactor, ending))
            .await
            .unwrap_or_default()
    };
    let c = Arc::clone(&ctx);
    let recorded = blocking(move || {
        c.commit(|s, _| {
            let events = match Run::of(s) {
                Some(now) if now == run => {
                    finished(s, &*c.clock, run.start.commit, outcome, output)
                }
                _ => Vec::new(),
            };
            (events, ())
        })
    })
    .await;
    if let Err(e) = recorded {
        eprintln!(
            "x100: project {}'s after-merge run is not in the log: {e}",
            ctx.id
        );
    }
}

fn finished(
    s: &ProjectState,
    clock: &dyn Clock,
    commit: CommitId,
    outcome: AfterMergeOutcome,
    output: String,
) -> Events {
    let lost = matches!(outcome, AfterMergeOutcome::Lost { .. });
    let notice = s
        .project()
        .filter(|p| !outcome.passed() && !(lost && p.after_merge.merged.is_some()))
        .map(|p| {
            let what = InboxItem::AfterMergeFailed {
                commit: commit.clone(),
                outcome: outcome.clone(),
                output: tail(&output, TOLD_LINES, TOLD_BYTES),
            };
            deliver(clock, p.lead, what)
        });
    let end = ProjectEvent::AfterMergeFinished {
        commit,
        outcome,
        output,
    };
    std::iter::once((Actor::Daemon, end))
        .chain(notice)
        .collect()
}

fn redacted_end(file: &Path, redactor: &x100_vault::Redactor, ending: Option<Vec<u8>>) -> String {
    let whole = std::fs::read(file).unwrap_or_default();
    let clean = redactor.redact(&whole);
    if clean != whole {
        let part = file.with_extension("part");
        if std::fs::write(&part, &clean).is_ok() {
            let _ = std::fs::rename(&part, file);
        }
    }
    let end = match ending {
        Some(bytes) => redactor.redact(&bytes),
        None => clean,
    };
    let from = end.len().saturating_sub(READ_END);
    tail(
        &String::from_utf8_lossy(&end[from..]),
        OUTPUT_LINES,
        OUTPUT_BYTES,
    )
}

fn fresh_dir(dir: &Path) -> Result<(), String> {
    if let Some(all) = dir.parent()
        && let Ok(entries) = std::fs::read_dir(all)
    {
        for e in entries.flatten() {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("could not make {}: {e}", dir.display()))
}

fn code_dir(ctx: &ProjectCtx) -> Result<PathBuf, String> {
    ctx.store
        .log
        .with_state(|s| s.project().and_then(|p| p.code_dir.clone()))
        .ok_or_else(|| "the project has no code folder yet".into())
}

fn could_not(why: impl Into<String>) -> AfterMergeOutcome {
    AfterMergeOutcome::CouldNotRun { why: why.into() }
}

fn exited(code: Option<i32>) -> AfterMergeOutcome {
    match code {
        Some(0) => AfterMergeOutcome::Passed,
        exit => AfterMergeOutcome::Failed { exit },
    }
}

async fn host(
    shared: &Shared,
    ctx: &ProjectCtx,
    run: &Run,
    dir: &Path,
    just_merged: bool,
) -> AfterMergeOutcome {
    let mut child = None;
    if just_merged {
        let code = match code_dir(ctx) {
            Ok(code) => code,
            Err(why) => return could_not(why),
        };
        if let Err(why) = fresh_dir(dir) {
            return could_not(why);
        }
        let socket = shared.data_dir.join("x100d.sock");
        let vars: [(&str, OsString); 5] = [
            ("X100_COMMIT", run.start.commit.0.clone().into()),
            ("X100_PROJECT", ctx.id.to_string().into()),
            ("X100_DATA_DIR", shared.data_dir.clone().into()),
            ("X100_SOCKET", socket.into()),
            ("X100_DAEMON_PID", std::process::id().to_string().into()),
        ];
        let spawned = tokio::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(WRAPPER)
            .arg("x100-after-merge")
            .arg(&run.start.command)
            .arg(dir)
            .current_dir(&code)
            .envs(vars)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .kill_on_drop(false)
            .spawn();
        match spawned {
            Ok(c) => child = Some(c),
            Err(e) => return could_not(format!("/bin/sh could not start: {e}")),
        }
    }
    let deadline = run.at + run.start.timeout;
    loop {
        let ended = child
            .as_mut()
            .is_some_and(|c| matches!(c.try_wait(), Ok(Some(_))));
        if let Some(code) = status(dir) {
            return exited(code);
        }
        let pid = read_pid(dir).or_else(|| child.as_ref().and_then(|c| c.id()));
        let gone = match pid {
            Some(pid) => ended || !group_alive(pid),
            None => ended || !just_merged,
        };
        if gone {
            if let Some(code) = status(dir) {
                return exited(code);
            }
            return AfterMergeOutcome::Lost {
                why: if pid.is_none() {
                    "it never started: the daemon stopped before it could".into()
                } else {
                    "it ended without leaving its exit status".into()
                },
            };
        }
        if ctx.clock.now() >= deadline {
            if let Some(pid) = pid {
                let _ = killpg(Pid::from_raw(pid as i32), Signal::SIGKILL);
            }
            if let Some(c) = child.as_mut() {
                let _ = c.wait().await;
            }
            return AfterMergeOutcome::TimedOut;
        }
        tokio::time::sleep(POLL).await;
    }
}

fn status(dir: &Path) -> Option<Option<i32>> {
    let text = std::fs::read_to_string(dir.join(STATUS)).ok()?;
    Some(text.trim().parse().ok())
}

fn read_pid(dir: &Path) -> Option<u32> {
    std::fs::read_to_string(dir.join(PID))
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn group_alive(pgid: u32) -> bool {
    !matches!(killpg(Pid::from_raw(pgid as i32), None), Err(Errno::ESRCH))
}

async fn sandboxed(
    shared: &Shared,
    ctx: &Arc<ProjectCtx>,
    run: &Run,
    dir: &Path,
) -> (AfterMergeOutcome, Option<Vec<u8>>) {
    match in_its_box(shared, ctx, run, dir).await {
        Err(why) => (could_not(why), None),
        Ok(Ran::TimedOut { output }) => (AfterMergeOutcome::TimedOut, Some(output)),
        Ok(Ran::Exited { status, output }) => (exited(status.and_then(|s| s.code())), Some(output)),
    }
}

async fn in_its_box(
    shared: &Shared,
    ctx: &Arc<ProjectCtx>,
    run: &Run,
    dir: &Path,
) -> Result<Ran, String> {
    let code = code_dir(ctx)?;
    fresh_dir(dir)?;
    let copy = dir.join("copy");
    let files = copy.join("files");
    let exported = {
        let (code, copy, files) = (code.clone(), copy.clone(), files.clone());
        let rev = run.start.commit.0.clone();
        tokio::task::spawn_blocking(move || export(&code, &copy, &files, &rev))
            .await
            .unwrap_or_else(|e| Err(format!("the copy stopped: {e}")))
    };
    exported?;
    let tmp = copy.join("tmp");
    std::fs::create_dir_all(&tmp).map_err(|e| format!("could not make {}: {e}", tmp.display()))?;
    let network = ctx.store.log.with_state(|s| {
        s.project()
            .and_then(|p| p.settings.after_merge.as_ref())
            .is_some_and(|a| a.network)
    });
    let made = shared
        .sandboxes
        .command_box(
            &(shared.settings)(),
            &format!("m{}", short(ctx.id)),
            &files,
            &files,
            network,
            &ctx.sandbox_mounts(),
        )
        .await;
    let the_box = made?;
    let command = format!("exec 2>&1\n{}", run.start.command);
    let owner = format!("after-merge {}", ctx.id);
    let vars: Vec<(String, OsString)> = ctx
        .sandbox_setup()
        .vars()
        .map(|(k, v)| (k, v.into()))
        .chain([
            ("X100_COMMIT".to_owned(), run.start.commit.0.clone().into()),
            ("X100_PROJECT".to_owned(), ctx.id.to_string().into()),
            ("X100_CHECKOUT".to_owned(), files.as_os_str().to_owned()),
        ])
        .collect();
    let env: Vec<(&str, &std::ffi::OsStr)> = vars
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_os_str()))
        .collect();
    let ran = in_sandbox(Contained {
        command_box: &the_box,
        command: &command,
        dir: &files,
        tmp: &tmp,
        env: &env,
        limit: run.start.timeout,
        registry: &shared.processes,
        owner: &owner,
        log: Some(&dir.join(OUTPUT)),
    })
    .await;
    the_box.end().await;
    let _ = std::fs::remove_dir_all(&copy);
    ran
}
