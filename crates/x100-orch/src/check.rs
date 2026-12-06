use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use x100_core::event::ProjectEvent;
use x100_core::review::{CheckOutcome, CheckRun, OUTPUT_BYTES, OUTPUT_LINES, tail};

use crate::Shared;
use crate::ctx::ProjectCtx;
use crate::eval::{Contained, Ran, export, in_sandbox, inside, short};
use crate::merging::{self, CheckJob, Next, Tell, WholeOutput};
use crate::store::blocking;

pub(crate) const WORK: &str = "checks";
const LOG: &str = "output.log";

pub(crate) const AT_ONCE: usize = 2;

pub(crate) fn spawn(shared: Arc<Shared>, ctx: Arc<ProjectCtx>, job: CheckJob) {
    if !ctx.checking.lock().expect("checks lock").insert(job.task) {
        return;
    }
    tokio::spawn(async move {
        let task = job.task;
        let in_lane = ctx.check_lane.lock().await;
        let slot = shared.checks.acquire().await.expect("never closed");
        let mut next = Next::Check(job);
        while let Next::Check(job) = next {
            room(&shared, ctx.sandbox_setup().build_room).await;
            let c = Arc::clone(&ctx);
            let current = {
                let job = job.clone();
                blocking(move || merging::current(&c, &job)).await
            };
            if current {
                run_and_record(&shared, &ctx, job).await;
            }
            next = advance(&shared, &ctx, task).await;
        }
        drop(slot);
        drop(in_lane);
        ctx.checking.lock().expect("checks lock").remove(&task);
    });
}

async fn room(shared: &Shared, build_room: Option<x100_core::capacity::ByteCount>) {
    loop {
        let floors = (shared.settings)();
        let disk = x100_core::sandbox::disk_needed(floors.disk_floor, build_room, 0);
        match (shared.room)() {
            Some(r) if r.memory_free < floors.memory_floor || r.disk_free < disk => {
                tokio::time::sleep(shared.room_recheck).await;
            }
            _ => return,
        }
    }
}

async fn advance(shared: &Shared, ctx: &Arc<ProjectCtx>, task: x100_core::id::TaskId) -> Next {
    let c = Arc::clone(ctx);
    let into_main = blocking(move || {
        c.store
            .log
            .with_state(|s| crate::tools::MergePlan::of(s, task).is_some())
    })
    .await;
    if into_main {
        let integrations = shared.desk.integrations();
        let settings = (shared.settings)();
        crate::integrate::maybe_auto_pull(ctx, integrations.as_deref(), &settings).await;
    }
    let c = Arc::clone(ctx);
    let (merged, next) = blocking(move || {
        let w = c.writer();
        merging::advance(&c, &w, task, Tell::Inbox)
    })
    .await;
    if into_main
        && merged.iter().any(|(_, e)| {
            matches!(
                e,
                ProjectEvent::Task {
                    event: x100_core::task::TaskEvent::Merged { .. },
                    ..
                }
            )
        })
    {
        crate::integrate::spawn_auto_push(
            Arc::clone(ctx),
            shared.desk.integrations(),
            (shared.settings)(),
        );
    }
    next
}

pub(crate) async fn drive(shared: Arc<Shared>, ctx: Arc<ProjectCtx>, task: x100_core::id::TaskId) {
    if let Next::Check(job) = advance(&shared, &ctx, task).await {
        spawn(shared, ctx, job);
    }
}

async fn run_and_record(shared: &Arc<Shared>, ctx: &Arc<ProjectCtx>, job: CheckJob) {
    let c = Arc::clone(ctx);
    let (task, commit) = (job.task, job.commit.clone());
    let wanted = blocking(move || {
        c.store.log.with_state(|s| {
            let still = s
                .merge_of(task)
                .is_some_and(|v| v.candidate == Some(&commit));
            still.then(|| s.project().and_then(|p| p.code_dir.clone()))
        })
    })
    .await;
    let Some(Some(dir)) = wanted else {
        return;
    };
    let Some((mut run_result, mut whole)) = run(shared, ctx, &dir, &job).await else {
        return;
    };
    let failed_exit = match run_result.outcome {
        CheckOutcome::Failed { exit } => Some(exit),
        CheckOutcome::TimedOut => Some(None),
        _ => None,
    };
    if let Some(exit) = failed_exit
        && crate::triage::should_retry_check_failure(
            shared,
            ctx,
            job.task,
            &job.command.command,
            exit,
            &run_result.output,
        )
        .await
    {
        let Some((retried, retried_whole)) = run(shared, ctx, &dir, &job).await else {
            return;
        };
        run_result = retried;
        whole = retried_whole;
    }
    let run = run_result;
    let c = Arc::clone(ctx);
    let recorded = blocking(move || {
        let whole = whole.and_then(|bytes| match c.store.files.put(&bytes) {
            Ok(hash) => Some(WholeOutput {
                hash,
                size: bytes.len() as u64,
            }),
            Err(e) => {
                eprintln!("x100: task {task}'s check output is not kept whole: {e}");
                None
            }
        });
        let hash = whole.as_ref().map(|w| w.hash.clone());
        let kept = c.commit(|s, clock| {
            let events = merging::checked(s, clock, run, whole).unwrap_or_default();
            let kept = events
                .iter()
                .any(|(_, e)| matches!(e, ProjectEvent::FileAdded(_)));
            (events, kept)
        });
        if let Some(hash) = hash
            && !matches!(kept, Ok(true))
            && !c
                .store
                .log
                .with_state(|s| s.files().any(|f| f.file.hash == hash))
        {
            let _ = c.store.files.remove(&hash);
        }
        kept.map(|_| ())
    })
    .await;
    if let Err(e) = recorded {
        eprintln!("x100: task {task}'s check is not in the log: {e}");
    }
}

async fn run(
    shared: &Shared,
    ctx: &Arc<ProjectCtx>,
    project_dir: &Path,
    job: &CheckJob,
) -> Option<(CheckRun, Option<Vec<u8>>)> {
    let started = ctx.clock.now();
    let work = ctx.store.dir.join(WORK).join(short(job.task));
    let files = work.join("files");
    let exported = {
        let (dir, out, work) = (project_dir.to_owned(), files.clone(), work.clone());
        let rev = job.commit.0.clone();
        tokio::task::spawn_blocking(move || export(&dir, &work, &out, &rev))
            .await
            .unwrap_or_else(|e| Err(format!("the copy stopped: {e}")))
    };
    let log = work.join(LOG);
    let ran = match exported {
        Err(why) => Some((CheckOutcome::CouldNotRun { why }, String::new())),
        Ok(_) => contained(shared, ctx, job, &work, &files, &log).await,
    };
    let whole = std::fs::read(&log).ok();
    let _ = std::fs::remove_dir_all(&work);
    let (outcome, output) = ran?;
    let took = ctx
        .clock
        .now()
        .as_millis()
        .saturating_sub(started.as_millis());
    let run = CheckRun {
        task: job.task,
        commit: job.commit.clone(),
        tree: job.tree.clone(),
        of: job.command.runs(),
        outcome,
        output,
        took: Duration::from_millis(took),
        reused: None,
        log: None,
    };
    Some((run, whole))
}

const STILL_WANTED_EVERY: Duration = Duration::from_millis(500);

async fn superseded(ctx: &Arc<ProjectCtx>, job: &CheckJob) {
    loop {
        tokio::time::sleep(STILL_WANTED_EVERY).await;
        let (c, task, commit, runs) = (
            Arc::clone(ctx),
            job.task,
            job.commit.clone(),
            job.command.runs(),
        );
        let wanted = blocking(move || {
            c.store.log.with_state(|s| {
                s.merge_of(task).is_some_and(|v| {
                    v.candidate == Some(&commit) && v.check.is_some_and(|c| c.runs() == runs)
                })
            })
        })
        .await;
        if !wanted {
            return;
        }
    }
}

async fn contained(
    shared: &Shared,
    ctx: &Arc<ProjectCtx>,
    job: &CheckJob,
    work: &Path,
    files: &Path,
    log: &Path,
) -> Option<(CheckOutcome, String)> {
    let could_not = |why: String| Some((CheckOutcome::CouldNotRun { why }, String::new()));
    let dir = match inside(files, &job.command.dir) {
        Ok(dir) => dir,
        Err(why) => return could_not(why),
    };
    let tmp = work.join("tmp");
    if let Err(e) = std::fs::create_dir_all(&tmp) {
        return could_not(format!("could not make {}: {e}", tmp.display()));
    }
    let setup = ctx.sandbox_setup();
    let made = shared
        .sandboxes
        .eval_box(
            &(shared.settings)(),
            &format!("c{}", short(job.task)),
            files,
            &dir,
            None,
            job.command.network,
            &ctx.sandbox_mounts(),
        )
        .await;
    let check_box = match made {
        Ok(b) => b,
        Err(why) => return could_not(why),
    };
    let command = format!("exec 2>&1\n{}", job.command.command);
    let owner = format!("check {} task {}", ctx.id, job.task);
    let vars: Vec<(String, std::ffi::OsString)> = setup
        .vars()
        .map(|(k, v)| (k, v.into()))
        .chain([("X100_CHECKOUT".to_owned(), files.as_os_str().to_owned())])
        .collect();
    let env: Vec<(&str, &std::ffi::OsStr)> = vars
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_os_str()))
        .collect();
    let ran = tokio::select! {
        ran = in_sandbox(Contained {
            eval_box: &check_box,
            command: &command,
            dir: &dir,
            tmp: &tmp,
            env: &env,
            limit: job.command.limit,
            registry: &shared.processes,
            owner: &owner,
            log: Some(log),
        }) => Some(ran),
        () = superseded(ctx, job) => None,
    };
    check_box.end().await;
    Some(match ran? {
        Err(why) => return could_not(why),
        Ok(Ran::TimedOut { output }) => (
            CheckOutcome::TimedOut,
            tail(
                &String::from_utf8_lossy(&output),
                OUTPUT_LINES,
                OUTPUT_BYTES,
            ),
        ),
        Ok(Ran::Exited { status, output }) => {
            let text = tail(
                &String::from_utf8_lossy(&output),
                OUTPUT_LINES,
                OUTPUT_BYTES,
            );
            let code = status.and_then(|s| s.code());
            let outcome = match code {
                Some(0) => CheckOutcome::Passed,
                Some(code @ (126 | 127)) => CheckOutcome::CouldNotRun {
                    why: format!(
                        "exited {code}: the command was not {}, or the command itself exited \
                         {code}{}",
                        if code == 127 { "found" } else { "run" },
                        text.lines()
                            .last()
                            .map(|l| format!("; its last line: {l}"))
                            .unwrap_or_default()
                    ),
                },
                exit => CheckOutcome::Failed { exit },
            };
            (outcome, text)
        }
    })
}
