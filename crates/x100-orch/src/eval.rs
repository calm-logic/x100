//! Running the objective's command at a round's end, in a sandbox of its own that no agent's
//! sandbox shares anything writable with.
//!
//! What keeps it out of the agents' reach, and the agents' code out of the builder's machine:
//!
//! - The command runs in a sandbox made for the one run, by the backend drivers use: the copy of
//!   main read-write, the hidden files read-only, the programs agents have read-only, a home and a
//!   `/tmp` of its own, no credential, no proxy, and no network unless the builder turned it on.
//!   The project's code under test reaches nothing else of the machine. With the daemon's
//!   `run_without_sandbox` on, it runs uncontained, as drivers then do.
//! - It runs on a copy of the project's main branch at one commit, exported with `git archive`
//!   into a directory under the project's store in the daemon's data directory. No sandbox shows
//!   any of the data directory but its own home, so no agent can read or change the copy while
//!   the command runs, and what agents do to their worktrees or branches meanwhile is not in it.
//! - The hidden files are in the project's `objective` directory beside it, given to the command
//!   as `X100_HIDDEN`. The command itself is in the project's log, which no sandbox shows, and
//!   `read_log` and `search_log` never print it.
//! - Its environment is a fixed few variables, not the daemon's, so nothing the daemon was started
//!   with reaches the project's code under test.
//! - The directory it starts in is resolved, links included, and must be inside the copy.
//! - Of its output, only the score and the lines it marks public reach anyone but the builder:
//!   [`x100_core::objective::read_output`].
//!
//! Its sandbox, and the process that enters it, are written down with the drivers', so a time
//! limit, a daemon that stops, and the next daemon after one that was killed each end everything
//! it started.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use x100_core::git::CommitId;
use x100_core::objective::{EvalFailure, EvalOutcome, Objective, RoundNo, read_output};
use x100_core::review::LOG_BYTES;

use x100_core::settings::DaemonSettings;

use crate::processes::ProcessRegistry;
use crate::sandbox::Sandboxes;

/// What one run gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Eval {
    pub commit: Option<CommitId>,
    pub outcome: EvalOutcome,
    pub took: Duration,
    pub summary: Vec<String>,
}

/// The most of the command's standard output that is read. The score is on its last line, so a
/// command that prints more has the rest dropped from the front.
const OUTPUT_MAX: usize = 1 << 20;

/// Where one run happens, and what it needs.
pub(crate) struct Run<'a> {
    pub project_dir: &'a Path,
    /// Made fresh for this run and removed after it.
    pub work: PathBuf,
    pub hidden: &'a Path,
    pub objective: &'a Objective,
    pub round: RoundNo,
    pub registry: &'a Arc<ProcessRegistry>,
    /// The name the process list knows this run by.
    pub owner: String,
    pub sandboxes: &'a Sandboxes,
    pub settings: DaemonSettings,
    /// What the project's setup gives every sandbox of its own.
    pub setup: x100_core::sandbox::SandboxSetup,
    /// What its setup and grants show every sandbox.
    pub mounts: Vec<x100_sandbox::Mount>,
    /// Short and unique among the machine's sandboxes: it names the run's sandbox.
    pub id: String,
}

/// Runs the command on main as it is now. `took` is measured on `clock`, so a run on the fake clock
/// records the same log every time.
pub(crate) async fn run(run: Run<'_>, clock: &dyn x100_core::Clock) -> Eval {
    let started = clock.now();
    let checkout = run.work.join("main");
    let exported = {
        let (dir, out) = (run.project_dir.to_owned(), checkout.clone());
        let work = run.work.clone();
        tokio::task::spawn_blocking(move || export(&dir, &work, &out, "HEAD"))
            .await
            .unwrap_or_else(|e| Err(format!("the export stopped: {e}")))
    };
    let (commit, outcome, summary) = match exported {
        Err(why) => (
            None,
            EvalOutcome::Failed(EvalFailure::CouldNotRun { why }),
            Vec::new(),
        ),
        Ok(commit) => {
            let (outcome, summary) = command(&run, &checkout).await;
            (Some(commit), outcome, summary)
        }
    };
    let _ = std::fs::remove_dir_all(&run.work);
    let took = clock.now().as_millis().saturating_sub(started.as_millis());
    Eval {
        commit,
        outcome,
        took: Duration::from_millis(took),
        summary,
    }
}

/// Exports the files of `rev`, as the project's checkout resolves it, into `out`, which is made
/// fresh under `work`. Blocks.
pub(crate) fn export(
    project: &Path,
    work: &Path,
    out: &Path,
    rev: &str,
) -> Result<CommitId, String> {
    let _ = std::fs::remove_dir_all(work);
    std::fs::create_dir_all(out).map_err(|e| format!("could not make {}: {e}", out.display()))?;
    let git = |args: &[&str]| {
        let mut c = std::process::Command::new("git");
        c.arg("-C")
            .arg(project)
            .args(["-c", "core.hooksPath=/dev/null"])
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("LC_ALL", "C");
        c
    };
    let spec = format!("{rev}^{{commit}}");
    let head = git(&["rev-parse", "--verify", "--end-of-options", &spec])
        .output()
        .map_err(|e| format!("git could not run: {e}"))?;
    if !head.status.success() {
        return Err(format!("there is no commit {rev} to copy out"));
    }
    let commit = String::from_utf8_lossy(&head.stdout).trim().to_owned();
    let mut archive = git(&["archive", "--format=tar", &commit])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("git archive could not start: {e}"))?;
    let tar = std::process::Command::new("tar")
        .arg("-x")
        .arg("-f")
        .arg("-")
        .arg("-C")
        .arg(out)
        .stdin(archive.stdout.take().expect("piped"))
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("tar could not start: {e}"))?;
    let archived = archive
        .wait()
        .map_err(|e| format!("git archive failed: {e}"))?;
    if !archived.success() || !tar.status.success() {
        return Err(format!(
            "main could not be copied out: {}",
            String::from_utf8_lossy(&tar.stderr).trim()
        ));
    }
    Ok(CommitId(commit))
}

/// Kills the run's process group if it is dropped before it is disarmed: a time limit, or the
/// daemon stopping while the run is under way.
pub(crate) struct Group<'a> {
    pid: Option<u32>,
    registry: &'a ProcessRegistry,
    owner: &'a str,
}

impl Group<'_> {
    fn kill(&mut self) {
        if let Some(pid) = self.pid.take() {
            let _ = killpg(Pid::from_raw(pid as i32), Signal::SIGKILL);
        }
        let _ = self.registry.forget_named(self.owner);
    }
}

impl Drop for Group<'_> {
    fn drop(&mut self) {
        self.kill();
    }
}

async fn command(run: &Run<'_>, checkout: &Path) -> (EvalOutcome, Vec<String>) {
    let failed = |why: String| {
        (
            EvalOutcome::Failed(EvalFailure::CouldNotRun { why }),
            vec![],
        )
    };
    let dir = match inside(checkout, &run.objective.dir) {
        Ok(dir) => dir,
        Err(why) => return failed(why),
    };
    let tmp = run.work.join("tmp");
    if let Err(e) = std::fs::create_dir_all(&tmp) {
        return failed(format!("could not make {}: {e}", tmp.display()));
    }
    let made = run
        .sandboxes
        .eval_box(
            &run.settings,
            &run.id,
            checkout,
            &dir,
            Some(run.hidden),
            run.objective.network,
            // The eval is the builder's own, run as it always was: a sandbox inside it is not
            // refused.
            true,
            &run.mounts,
        )
        .await;
    let eval_box = match made {
        Ok(b) => b,
        Err(why) => return failed(why),
    };
    let ran = in_box(run, &eval_box, checkout, &dir, &tmp).await;
    eval_box.end().await;
    ran
}

/// Where the command starts: `dir` in the copy, resolved through any link, refused unless it is a
/// directory inside the copy. A link the agents committed must not take it elsewhere.
pub(crate) fn inside(checkout: &Path, dir: &Path) -> Result<PathBuf, String> {
    let root = checkout
        .canonicalize()
        .map_err(|e| format!("the copy of main cannot be read: {e}"))?;
    let resolved = root
        .join(dir)
        .canonicalize()
        .map_err(|_| format!("main has no directory {} to run in", dir.display()))?;
    if !resolved.starts_with(&root) {
        return Err(format!(
            "the directory {} leads out of main through a link",
            dir.display()
        ));
    }
    if !resolved.is_dir() {
        return Err(format!("{} in main is not a directory", dir.display()));
    }
    Ok(resolved)
}

async fn in_box(
    run: &Run<'_>,
    eval_box: &crate::sandbox::EvalBox,
    checkout: &Path,
    dir: &Path,
    tmp: &Path,
) -> (EvalOutcome, Vec<String>) {
    let env = [
        ("X100_HIDDEN", run.hidden.as_os_str()),
        ("X100_CHECKOUT", checkout.as_os_str()),
    ];
    let round = run.round.to_string();
    let mut env: Vec<(&str, &std::ffi::OsStr)> = env.to_vec();
    env.push(("X100_ROUND", std::ffi::OsStr::new(&round)));
    env.extend(
        run.setup
            .env
            .iter()
            .map(|(k, v)| (k.as_str(), std::ffi::OsStr::new(v))),
    );
    let ran = in_sandbox(Contained {
        eval_box,
        command: &run.objective.command,
        dir,
        tmp,
        env: &env,
        limit: run.objective.eval_limit,
        registry: run.registry,
        owner: &run.owner,
        log: None,
    })
    .await;
    match ran {
        Err(why) => (
            EvalOutcome::Failed(EvalFailure::CouldNotRun { why }),
            vec![],
        ),
        Ok(Ran::TimedOut { .. }) => (EvalOutcome::Failed(EvalFailure::TimedOut), Vec::new()),
        Ok(Ran::Exited { status, output }) => {
            let text = String::from_utf8_lossy(&output);
            let (score, summary) = read_output(&text);
            let outcome = match score {
                Some(s) => EvalOutcome::Score(s),
                None => EvalOutcome::Failed(EvalFailure::NoScore {
                    exit: status.and_then(|s| s.code()),
                }),
            };
            (outcome, summary)
        }
    }
}

/// A shell command to run in a sandbox made for one run, an eval's or a check's.
pub(crate) struct Contained<'a> {
    pub eval_box: &'a crate::sandbox::EvalBox,
    /// For `/bin/sh -c`.
    pub command: &'a str,
    pub dir: &'a Path,
    /// The run's `TMPDIR` when it runs uncontained; a sandbox has a `/tmp` of its own.
    pub tmp: &'a Path,
    /// Set beside `PATH`, `USER`, `LANG`, `LC_ALL` and `HOME`, the only ones of the daemon's.
    pub env: &'a [(&'a str, &'a std::ffi::OsStr)],
    pub limit: Duration,
    pub registry: &'a Arc<ProcessRegistry>,
    /// The name the process list knows the run by.
    pub owner: &'a str,
    /// Where to write the whole of what it prints, up to [`LOG_BYTES`], beside the end kept in
    /// memory. A check keeps it; an eval reads only its last lines.
    pub log: Option<&'a Path>,
}

/// How a contained run ended.
pub(crate) enum Ran {
    /// It exited, or was ended by a signal (`None` when its status could not be read), with the
    /// end of its standard output.
    Exited {
        status: Option<std::process::ExitStatus>,
        output: Vec<u8>,
    },
    /// It ran past its limit and was stopped with everything it started, with the end of what
    /// it printed until then.
    TimedOut { output: Vec<u8> },
}

/// Runs `c.command` in its box and reads its standard output, keeping the last [`OUTPUT_MAX`]
/// bytes, and the first [`LOG_BYTES`] in `c.log` when it names a file. Standard error is
/// discarded. Whatever it leaves running is killed with it. `Err` when
/// it could not start.
pub(crate) async fn in_sandbox(c: Contained<'_>) -> Result<Ran, String> {
    let line = c.eval_box.wrap.apply(x100_drivers::CommandLine {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), c.command.to_owned().into()],
    });
    let mut cmd = tokio::process::Command::new(&line.program);
    cmd.args(&line.args);
    if !c.eval_box.contained() {
        cmd.env("TMPDIR", c.tmp);
    }
    std::fs::create_dir_all(&c.eval_box.home)
        .map_err(|e| format!("could not make {}: {e}", c.eval_box.home.display()))?;
    cmd.current_dir(c.dir)
        .env_clear()
        .envs(
            ["PATH", "USER", "LANG", "LC_ALL"]
                .into_iter()
                .filter_map(|k| std::env::var(k).ok().map(|v| (k, v))),
        )
        .env("HOME", &c.eval_box.home)
        .envs(c.env.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .kill_on_drop(true);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("the command could not start: {e}"))?;
    let mut group = Group {
        pid: child.id(),
        registry: c.registry,
        owner: c.owner,
    };
    if let Some(pid) = group.pid
        && let Err(e) = c.registry.record_named(c.owner, pid)
    {
        eprintln!("x100: could not write down {}'s process: {e}", c.owner);
    }
    let mut log = match c.log {
        Some(path) => Some(Log::create(path).await?),
        None => None,
    };
    let mut stdout = child.stdout.take().expect("piped");
    let mut reader = tokio::spawn(async move {
        let mut kept: Vec<u8> = Vec::new();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            match stdout.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if let Some(log) = &mut log {
                        log.write(&buf[..n]).await;
                    }
                    kept.extend_from_slice(&buf[..n]);
                    if kept.len() > OUTPUT_MAX {
                        kept.drain(..kept.len() - OUTPUT_MAX);
                    }
                }
            }
        }
        if let Some(log) = log {
            log.finish().await;
        }
        kept
    });
    let waited = tokio::time::timeout(c.limit, child.wait()).await;
    // Whatever it left running in the background goes with it, which also closes its output.
    group.kill();
    let Ok(status) = waited else {
        // The group is gone, so its output closes; a process that left the group could hold it
        // open, so the reader gets a moment and no more.
        let output = match tokio::time::timeout(Duration::from_secs(5), &mut reader).await {
            Ok(kept) => kept.unwrap_or_default(),
            Err(_) => {
                reader.abort();
                Vec::new()
            }
        };
        return Ok(Ran::TimedOut { output });
    };
    let output = reader.await.unwrap_or_default();
    Ok(Ran::Exited {
        status: status.ok(),
        output,
    })
}

/// The whole of a run's output as it is written to a file, up to [`LOG_BYTES`].
struct Log {
    file: tokio::fs::File,
    written: u64,
}

impl Log {
    async fn create(path: &Path) -> Result<Log, String> {
        let file = tokio::fs::File::create(path)
            .await
            .map_err(|e| format!("could not make {}: {e}", path.display()))?;
        Ok(Log { file, written: 0 })
    }

    /// A write that fails loses the log's rest and not the run: the end is still kept in memory.
    async fn write(&mut self, bytes: &[u8]) {
        let room = LOG_BYTES.saturating_sub(self.written);
        if room == 0 {
            return;
        }
        let take = bytes.len().min(usize::try_from(room).unwrap_or(usize::MAX));
        self.written += take as u64;
        let mut ok = self.file.write_all(&bytes[..take]).await.is_ok();
        if self.written == LOG_BYTES {
            let note = format!(
                "\n[x100 kept the first {} MiB of this output; its end is in the check's record]\n",
                LOG_BYTES >> 20
            );
            ok &= self.file.write_all(note.as_bytes()).await.is_ok();
        }
        if !ok {
            self.written = LOG_BYTES;
        }
    }

    /// Waits for what was written to reach the file, so it is whole when the run is over.
    async fn finish(mut self) {
        let _ = self.file.flush().await;
    }
}

/// Scores round `round` if it is waiting for its score: runs the eval, then records the score, the
/// next round and the chief's inbox items in one append. A round already scored is left as it is,
/// so a second run, after a restart, records nothing twice.
pub(crate) async fn score(
    shared: Arc<crate::Shared>,
    ctx: Arc<crate::ctx::ProjectCtx>,
    round: RoundNo,
) {
    let read = Arc::clone(&ctx);
    let found = crate::store::blocking(move || {
        read.store.log.with_state(|s| {
            let waiting = matches!(
                s.round(round)?.state,
                x100_core::objective::RoundState::Ended(_)
            );
            let dir = s.project()?.code_dir.clone()?;
            waiting.then(|| (s.objective().cloned(), dir))
        })
    })
    .await;
    let Some((Some(objective), dir)) = found else {
        return;
    };
    let eval = run(
        Run {
            project_dir: &dir,
            work: ctx.store.dir.join("evals").join(round.to_string()),
            hidden: &objective.hidden,
            objective: &objective.objective,
            round,
            registry: &shared.processes,
            owner: format!("eval {} round {round}", ctx.id),
            sandboxes: &shared.sandboxes,
            settings: (shared.settings)(),
            setup: ctx.sandbox_setup(),
            mounts: ctx.sandbox_mounts(),
            id: format!("e{round}-{}", short(ctx.id)),
        },
        &*ctx.clock,
    )
    .await;
    let write = Arc::clone(&ctx);
    let recorded = crate::store::blocking(move || {
        write.commit(|s, clock| (crate::rounds::scored(s, clock, round, &eval), ()))
    })
    .await;
    if let Err(e) = recorded {
        eprintln!("x100: round {round}'s score is not in the log: {e}");
    }
}

/// The last ten characters of an id, as sandboxes are named.
pub(crate) fn short(id: impl std::fmt::Display) -> String {
    let s = id.to_string().to_ascii_lowercase();
    s[s.len().saturating_sub(10)..].to_owned()
}
