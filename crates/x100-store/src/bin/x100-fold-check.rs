//! `x100-fold-check DATA_DIR [--tasks] [--threads]`: opens a daemon's data directory as the daemon does at
//! start, folding its own log and every project's, and says for each project whether it folds,
//! how many events it holds and how many tasks are in each status. With `--tasks`, it also prints
//! one line per task, `task <project> <task> <status>`, for comparing two builds' folds. With
//! `--threads`, it also reads every agent's transcript through the thread reads, and says for each
//! agent how many entries it holds, how many threads they make (a driver's own, and each
//! subagent's), how many of those are historical, written before threads were kept, and whether
//! reading every thread whole gives each entry once, in order, under its own driver.
//!
//! A migration of stored logs is done only when this, built from the commit that will run, folds
//! every project: `scripts/migrate-issue-statuses.py` runs it after rewriting and refuses to call
//! the migration done otherwise. It takes the locks the daemon takes, so it refuses while a daemon
//! holds the directory. It exits 0 when everything folds and 1 when anything does not.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use x100_core::time::{FakeClock, Timestamp};
use x100_store::{ProjectStore, open_daemon_log, project_dir};

fn main() -> ExitCode {
    let mut data = None;
    let mut tasks = false;
    let mut threads = false;
    for arg in std::env::args_os().skip(1) {
        if arg == "--tasks" {
            tasks = true;
        } else if arg == "--threads" {
            threads = true;
        } else if data.is_none() {
            data = Some(PathBuf::from(arg));
        } else {
            data = None;
            break;
        }
    }
    let Some(data) = data else {
        eprintln!("usage: x100-fold-check DATA_DIR [--tasks] [--threads]");
        return ExitCode::from(2);
    };
    if !data.join("daemon.sqlite").is_file() {
        eprintln!(
            "{} is not a daemon's data directory: it has no daemon.sqlite",
            data.display()
        );
        return ExitCode::from(2);
    }
    // Nothing is appended, so no time is taken from the clock.
    let clock = Arc::new(FakeClock::new(Timestamp::from_millis(0)));
    let daemon = match open_daemon_log(&data, clock.clone()) {
        Ok(log) => log,
        Err(e) => {
            println!("daemon log: does not fold: {e}");
            return ExitCode::FAILURE;
        }
    };
    let state = daemon.state();
    println!(
        "daemon log: folds, {} events",
        state.seq().map_or(0, |s| s.0)
    );
    let mut failed = 0;
    let ids: Vec<_> = state.projects().map(|(id, _)| id).collect();
    for id in ids {
        let store = match ProjectStore::open(&project_dir(&data, id), clock.clone()) {
            Ok(store) => store,
            Err(e) => {
                failed += 1;
                println!("{id}: does not fold: {e}");
                continue;
            }
        };
        let project = store.log.state();
        let name = project
            .project()
            .and_then(|p| p.name())
            .unwrap_or("not named yet");
        let mut by_status = BTreeMap::<&str, usize>::new();
        let (mut open, mut closed) = (0, 0);
        for task in project.tasks() {
            *by_status.entry(task.state.name()).or_default() += 1;
            if task.state.is_finished() {
                closed += 1;
            } else {
                open += 1;
            }
        }
        let statuses: Vec<String> = by_status.iter().map(|(s, n)| format!("{s} {n}")).collect();
        println!(
            "{id} ({name}): folds, {} events; {open} tasks open, {closed} closed; {}",
            project.seq().map_or(0, |s| s.0),
            statuses.join(", ")
        );
        if tasks {
            for task in project.tasks() {
                println!("task {id} {} {}", task.task.id, task.state.name());
            }
        }
        if threads && !read_threads(&store, id) {
            failed += 1;
        }
    }
    if failed > 0 {
        println!("{failed} project(s) do not fold");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

/// Reads every agent's transcript through the thread reads and says what they hold. `false` if
/// any agent's threads do not hold its entries once each, in order, under their own drivers.
fn read_threads(store: &ProjectStore, project: x100_core::id::ProjectId) -> bool {
    let agents: Vec<_> = store.log.state().agents().map(|a| a.id).collect();
    let mut sound = true;
    for agent in agents {
        let whole = match store.transcripts.read(agent, None, usize::MAX >> 1) {
            Ok(rows) => rows,
            Err(e) => {
                println!("threads {project} {agent}: the transcript does not read: {e}");
                sound = false;
                continue;
            }
        };
        if whole.is_empty() {
            continue;
        }
        let listed = match store.transcripts.threads(agent) {
            Ok(listed) => listed,
            Err(e) => {
                println!("threads {project} {agent}: the threads do not list: {e}");
                sound = false;
                continue;
            }
        };
        let (mut read, mut ok) = (0u64, true);
        for t in &listed {
            match store.transcripts.read_thread(
                agent,
                t.driver,
                t.call.as_deref(),
                None,
                usize::MAX >> 1,
            ) {
                Ok(rows) => {
                    read += rows.len() as u64;
                    ok &= rows.len() as u64 == t.entries
                        && rows.windows(2).all(|w| w[0].0 < w[1].0)
                        && rows.iter().all(|(_, e)| {
                            e.driver == t.driver && e.parent.as_deref() == t.call.as_deref()
                        });
                }
                Err(e) => {
                    println!("threads {project} {agent}: a thread does not read: {e}");
                    ok = false;
                }
            }
        }
        ok &= read == whole.len() as u64;
        let historical = listed.iter().filter(|t| t.historical).count();
        let children = listed.iter().filter(|t| t.call.is_some()).count();
        println!(
            "threads {project} {agent}: {} entries, {} threads ({children} of subagents), \
             {historical} historical, reads {}",
            whole.len(),
            listed.len(),
            if ok { "whole" } else { "WRONG" }
        );
        sound &= ok;
    }
    sound
}
