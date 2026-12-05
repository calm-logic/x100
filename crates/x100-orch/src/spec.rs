//! What a driver is started with besides its model: where it works, how it reaches the daemon's
//! tools, the builder's login it runs on, and what it may do without asking.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use x100_core::credential::Projects;
use x100_core::driver::Purpose;
use x100_core::id::{AgentId, DriverId, HarnessId};
use x100_drivers::{DriverSpec, Harness, Permissions, SpawnHook, StallPolicy};
use x100_router::Choice;
use x100_vault::Requester;

use crate::Shared;
use crate::ctx::ProjectCtx;
use crate::sandbox::Placed;

/// What every driver may do without asking, set here and nowhere else.
///
/// Every driver runs in its agent's sandbox, which shows it its worktree, a home of its own and
/// the programs it runs, and nothing else of the builder's, and whose only way out is the vault's
/// proxy. So the harnesses' own permission prompts and their own sandboxes are off: a command
/// runs inside x100's sandbox without asking, and the daemon's own tools are still gated by the
/// desk. A daemon whose builder turned on `run_without_sandbox` runs drivers like this with no
/// sandbox, which that setting says is unsafe. Nothing prompts on the terminal: nobody can type
/// into it.
pub(crate) const PERMISSIONS: Permissions = Permissions::AllowAll;

/// What a model is told about where it works, before it plans work it could not carry out. A
/// driver started before the project has code works in a scratch directory, and is told so. One
/// that `hands_out` its work, the chief's or a lead's, is told its copy is for checking work. One
/// in a sandbox is told what it has of the shared toolchain (`toolchain`), so it neither probes
/// for a Node nor fetches a browser.
pub(crate) fn workspace(
    scratch: bool,
    hands_out: bool,
    contained: bool,
    toolchain: Option<&str>,
) -> String {
    let place = if scratch {
        "Your working directory is a scratch directory: the project is not set up yet and has no \
         code. Nothing you write there is kept, so do not start work in it."
    } else if hands_out {
        "Your working directory is your own copy of the project, on a git branch of its own that \
         takes main in at each turn, for checking the work your agents land: read it, run its \
         tests, start it. Do not change its files: nothing in it lands. Each task's work lands on \
         main as one commit when its delegator accepts it."
    } else {
        "Your working directory is your own copy of the project, on a git branch of its own. \
         Change files only there; they are committed when you report."
    };
    let rules = if contained {
        "You run in a sandbox of your own: you may run commands, install and build what the work \
         needs, and change anything in your working directory and your home. Nothing else of \
         the machine is there. Web requests go out through x100's proxy. To leave a server or \
         other long-running command running after your turn, start it with `start_process`, \
         since commands you start yourself end with you."
    } else {
        "You run without a sandbox, on the builder's own machine and account: run only what the \
         work needs, and change nothing outside your working directory."
    };
    match toolchain {
        Some(tools) => format!("{place} {rules}\n{tools}"),
        None => format!("{place} {rules}"),
    }
}

/// Copies the files of `session` under `from` into `to`, each at the same place, so a driver in
/// another sandbox can resume it: every file, and everything in every folder, whose name holds
/// the session's id. That is how Claude Code (`projects/<dir>/<id>.jsonl`), Codex
/// (`sessions/<date>/rollout-<time>-<id>.jsonl`) and Antigravity (`conversations/<id>.pb`,
/// `brain/<id>/`) name a session's files, and Claude Code finds a session by its id from any
/// working directory. Returns how many files it copied.
///
/// Both folders belong to sandboxes the agent writes, and the daemon copies outside them, so
/// no link is followed either way: one in `from` is skipped, a file is opened without
/// following one, and one in `to` is replaced by a folder or left in place of a file. What `to`
/// already has is kept.
pub(crate) fn carry_session(from: &Path, to: &Path, session: &str) -> std::io::Result<usize> {
    use std::io::ErrorKind;
    use std::os::unix::fs::OpenOptionsExt;

    fn walk(
        from: &Path,
        to: &Path,
        rel: &Path,
        session: &str,
        whole: bool,
        copied: &mut usize,
    ) -> std::io::Result<()> {
        for entry in std::fs::read_dir(from.join(rel))? {
            let entry = entry?;
            let kind = entry.file_type()?;
            let name = entry.file_name();
            let at = rel.join(&name);
            let named = whole || name.to_string_lossy().contains(session);
            if kind.is_dir() {
                walk(from, to, &at, session, named, copied)?;
            } else if kind.is_file() && named {
                let mut source = std::fs::OpenOptions::new()
                    .read(true)
                    .custom_flags(nix::libc::O_NOFOLLOW)
                    .open(from.join(&at))?;
                let dir = crate::sandbox::real_dir(to, rel)?;
                match std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(dir.join(&name))
                {
                    Ok(mut dest) => {
                        std::io::copy(&mut source, &mut dest)?;
                        *copied += 1;
                    }
                    Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(())
    }

    let mut copied = 0;
    walk(from, to, Path::new(""), session, false, &mut copied)?;
    Ok(copied)
}

/// Session continuity and prompt-cache options for one driver start.
#[derive(Debug, Clone, Default)]
pub(crate) struct SessionOpts {
    pub initial_context: String,
    pub resume: Option<String>,
    pub session_dir: Option<PathBuf>,
    pub long_cache: bool,
}

/// `dir` is the agent's worktree, or the project's scratch directory before it has code. `tools` is where it reaches the daemon's tools, which the desk issued it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build(
    shared: &Shared,
    ctx: &Arc<ProjectCtx>,
    harness: &dyn Harness,
    driver: DriverId,
    choice: &Choice,
    dir: PathBuf,
    start_pack: String,
    placed: &Placed,
    tools: x100_drivers::ToolEndpoint,
    session: SessionOpts,
) -> DriverSpec {
    let mut env = placed.env.clone();
    env.extend(ctx.sandbox_setup().vars());
    env.extend(api_key(shared, ctx, choice.harness, harness));
    DriverSpec {
        driver,
        model: choice.model.clone(),
        effort: choice.effort,
        dir,
        state: placed.state.clone(),
        wrap: placed.wrap.clone(),
        expose: placed.expose.clone(),
        tmp: placed.tmp.clone(),
        start_pack,
        initial_context: session.initial_context,
        tools: Some(tools),
        env,
        stall: StallPolicy::from_settings(&(shared.settings)()),
        permissions: PERMISSIONS,
        // The path is passed on to the harness, which reaches the login there; x100 never opens it.
        login: placed.login.clone(),
        resume: session.resume,
        session_dir: session.session_dir,
        long_cache: session.long_cache,
        // Each process is written down before any handshake, since a daemon killed during one
        // would otherwise leave a process nobody recorded. A terminal driver of Codex has two. A
        // blocking write, but a short one.
        on_spawn: SpawnHook::new({
            let processes = Arc::clone(&shared.processes);
            move |pid| {
                if let Err(e) = processes.record(driver, pid) {
                    eprintln!("x100: could not write down driver {driver}'s process: {e}");
                }
            }
        }),
    }
}

/// Puts `driver` in its agent's sandbox, and records the processes of a sandbox that had to be
/// replaced, such as the scratch directory's once the project has code.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn place(
    shared: &Shared,
    ctx: &Arc<ProjectCtx>,
    agent: AgentId,
    driver: DriverId,
    task: Option<x100_core::id::TaskId>,
    harness_id: HarnessId,
    harness: &dyn Harness,
    dir: &Path,
) -> Result<Placed, String> {
    let requester = Requester {
        project: ctx.id,
        agent,
        driver,
        purpose: Purpose::Work,
    };
    let settings = (shared.settings)();
    let git = match ctx.git() {
        Some(git) if dir.join(".git").is_file() => {
            let branch = task.map_or_else(
                || crate::branches::branch(agent),
                |t| crate::branches::task_branch(agent, t),
            );
            let worktree = dir.to_path_buf();
            let uncontained = settings.run_without_sandbox;
            tokio::task::spawn_blocking(move || git_private(&git, &worktree, &branch, uncontained))
                .await
                .map_err(|e| e.to_string())??
        }
        _ => None,
    };
    let placed = shared
        .sandboxes
        .place(
            &settings,
            requester,
            task,
            dir,
            shared.desk.tools_addr(),
            git,
            login(shared, harness_id, harness),
            &ctx.sandbox_mounts(),
            &harness.login_hosts(),
            &provider_hosts(harness),
            harness.telemetry(),
        )
        .await?;
    crate::processes_ended(ctx, vec![(agent, placed.ended.clone())]).await;
    Ok(placed)
}

/// What a sandbox over `worktree` writes instead of the project's repository. A driver run
/// without a sandbox writes the repository itself, so its worktree's private store, if an
/// earlier sandbox left one, is taken and removed: one left behind would hold a ref the branch
/// has moved on from.
pub(crate) fn git_private(
    git: &x100_store::git::Git,
    worktree: &Path,
    branch: &str,
    uncontained: bool,
) -> Result<Option<x100_sandbox::GitPrivate>, String> {
    if uncontained {
        if git
            .unresolved_head(worktree, branch)
            .map_err(|e| e.to_string())?
            .is_none()
        {
            git.forget_private(worktree);
        }
        return Ok(None);
    }
    let p = git
        .private_for(worktree, branch)
        .map_err(|e| format!("the worktree's git could not be set up for its sandbox: {e}"))?;
    Ok(Some(x100_sandbox::GitPrivate {
        common: p.common,
        objects: p.objects,
        info: p.info,
        shared: p.shared,
        refs: p.refs,
        logs: p.logs,
        commondir: p.commondir,
    }))
}

/// The hosts of the model provider a harness's drivers reach: its login's hosts, or the host its
/// API key goes to. The gate is not asked about them, since x100 chose them, not the agent.
pub(crate) fn provider_hosts(harness: &dyn Harness) -> Vec<String> {
    let mut hosts = harness.login_hosts();
    hosts.extend(harness.api_key().map(|k| k.host));
    hosts
}

/// A harness run on an API key gets its explicitly bound vault credential when it has one, or
/// else a reference to the first credential that may go to its provider's host from this project,
/// which the proxy swaps for the value there.
pub(crate) fn api_key(
    shared: &Shared,
    ctx: &ProjectCtx,
    harness_id: x100_core::id::HarnessId,
    harness: &dyn Harness,
) -> Option<(String, String)> {
    let key = harness.api_key()?;
    shared.daemon.with_state(|d| {
        if let Some(bound) = d.harness(harness_id).and_then(|h| h.credential) {
            return Some((key.env.clone(), bound.to_string()));
        }
        d.credentials()
            .map(|r| &r.credential)
            .find(|c| {
                let project = match &c.scope.projects {
                    Projects::All => true,
                    Projects::Only(p) => p.contains(&ctx.id),
                };
                project
                    && c.scope
                        .hosts
                        .iter()
                        .any(|h| h.eq_ignore_ascii_case(&key.host))
            })
            .map(|c| (key.env.clone(), c.reference.to_string()))
    })
}

/// The builder's login a driver of `harness_id` runs on, if it runs on one, and what its program
/// needs of it. A sandbox shows that and nothing of any other harness's login, since x100 never
/// gives an agent more of a credential than its driver needs.
pub(crate) fn login(
    shared: &Shared,
    harness_id: HarnessId,
    harness: &dyn Harness,
) -> Option<crate::sandbox::Login> {
    let dir = shared.daemon.with_state(|d| {
        d.harness(harness_id)
            .and_then(|h| h.login.as_ref())
            .map(|l| PathBuf::from(&l.0))
    })?;
    Some(crate::sandbox::Login {
        harness: harness_id,
        dir,
        files: harness.login_files(),
    })
}

#[cfg(test)]
mod carry_tests {
    use super::carry_session;

    const ID: &str = "3b0a1d2c-1111-4222-8333-944455556666";

    /// A session's files reach the new sandbox's folder at the same places, and nothing else
    /// does: another session's files, a link the agent left, or what the new folder already has.
    #[test]
    fn a_sessions_files_are_copied_and_nothing_else() {
        let base = tempfile::tempdir().unwrap();
        let (from, to) = (base.path().join("from"), base.path().join("to"));
        let claude = from.join("projects/-work-old");
        let codex = from.join("sessions/2026/12/02");
        for d in [&claude, &codex, &claude.join(ID).join("tool-results")] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(claude.join(format!("{ID}.jsonl")), "conversation").unwrap();
        std::fs::write(claude.join(ID).join("tool-results/a.txt"), "result").unwrap();
        std::fs::write(
            codex.join(format!("rollout-2026-12-02T10-00-00-{ID}.jsonl")),
            "thread",
        )
        .unwrap();
        std::fs::write(claude.join("other-session.jsonl"), "not this one").unwrap();
        let secret = base.path().join("secret");
        std::fs::write(&secret, "the builder's").unwrap();
        std::os::unix::fs::symlink(&secret, claude.join(format!("{ID}-link.jsonl"))).unwrap();
        std::fs::create_dir_all(to.join("projects/-work-old")).unwrap();
        std::fs::write(to.join(format!("projects/-work-old/{ID}.jsonl")), "newer").unwrap();

        let copied = carry_session(&from, &to, ID).unwrap();

        assert_eq!(
            copied, 2,
            "the tool result and the Codex thread; the newer file stays"
        );
        let read = |p: &str| std::fs::read_to_string(to.join(p)).unwrap();
        assert_eq!(read(&format!("projects/-work-old/{ID}.jsonl")), "newer");
        assert_eq!(
            read(&format!("projects/-work-old/{ID}/tool-results/a.txt")),
            "result"
        );
        assert_eq!(
            read(&format!(
                "sessions/2026/12/02/rollout-2026-12-02T10-00-00-{ID}.jsonl"
            )),
            "thread"
        );
        assert!(!to.join("projects/-work-old/other-session.jsonl").exists());
        assert!(
            !to.join(format!("projects/-work-old/{ID}-link.jsonl"))
                .exists()
        );
    }

    /// A link the agent left in the new sandbox's folder does not take the copy elsewhere.
    #[test]
    fn a_link_in_the_new_folder_is_not_followed() {
        let base = tempfile::tempdir().unwrap();
        let (from, to) = (base.path().join("from"), base.path().join("to"));
        std::fs::create_dir_all(from.join("projects/p")).unwrap();
        std::fs::write(from.join(format!("projects/p/{ID}.jsonl")), "conversation").unwrap();
        let elsewhere = base.path().join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        std::os::unix::fs::symlink(&elsewhere, to.join("projects")).unwrap();

        assert_eq!(carry_session(&from, &to, ID).unwrap(), 1);
        assert!(
            std::fs::symlink_metadata(to.join("projects"))
                .unwrap()
                .is_dir()
        );
        assert!(std::fs::read_dir(&elsewhere).unwrap().next().is_none());
    }
}
