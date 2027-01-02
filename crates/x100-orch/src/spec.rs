use std::path::{Path, PathBuf};
use std::sync::Arc;

use x100_core::credential::Projects;
use x100_core::fold::DaemonState;
use x100_core::id::{AgentId, CredentialRef, HarnessId, ProjectId};
use x100_core::run::{Lease, RunPurpose};
use x100_harness::{ConnectionSpec, Harness, Permissions, SpawnHook, StallPolicy};
use x100_router::Choice;
use x100_vault::Requester;

use crate::Shared;
use crate::ctx::ProjectCtx;
use crate::sandbox::Placed;

pub(crate) const PERMISSIONS: Permissions = Permissions::AllowAll;

pub(crate) fn workspace(hands_out: bool, contained: bool, toolchain: Option<&str>) -> String {
    let place = if hands_out {
        "Your copy takes in main on wake. Inspect and test it. What you change in it lands only \
         when you call `land`."
    } else {
        "Work only in your project checkout. Your changes are committed when you report."
    };
    let rules = if contained {
        "Sandboxed. Install and build here. Web requests use the project proxy. Use `start_process` \
         for servers that must survive this connection."
    } else {
        "You run without a sandbox, on the builder's own machine and account: run only what the \
         work needs, and change nothing outside your working directory."
    };
    match toolchain {
        Some(tools) => format!("{place} {rules}\n{tools}"),
        None => format!("{place} {rules}"),
    }
}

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

#[derive(Debug, Clone, Default)]
pub(crate) struct SessionOpts {
    pub initial_context: String,
    pub resume: Option<String>,
    pub session_dir: Option<PathBuf>,
    pub long_cache: bool,
    pub long_history: bool,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build(
    shared: &Shared,
    ctx: &Arc<ProjectCtx>,
    harness: &dyn Harness,
    lease: Lease,
    choice: &Choice,
    dir: PathBuf,
    system_prompt: String,
    placed: &Placed,
    tools: x100_harness::ToolEndpoint,
    session: SessionOpts,
) -> ConnectionSpec {
    let mut env = placed.env.clone();
    env.extend(api_key(shared, ctx, choice.harness, harness));
    ConnectionSpec {
        lease,
        model: choice.model.clone(),
        effort: choice.effort,
        dir,
        state: placed.state.clone(),
        wrap: placed
            .wrap
            .clone()
            .with_vars(ctx.sandbox_setup().vars().collect()),
        expose: placed.expose.clone(),
        tmp: placed.tmp.clone(),
        system_prompt,
        initial_context: session.initial_context,
        tools: Some(placed.tools(tools)),
        env,
        stall: StallPolicy::from_settings(&(shared.settings)()),
        permissions: PERMISSIONS,
        login: placed.login.clone(),
        resume: session.resume,
        session_dir: session.session_dir,
        long_cache: session.long_cache,
        long_history: session.long_history,
        code_mode: ctx.code_mode(),
        on_spawn: SpawnHook::new({
            let processes = Arc::clone(&shared.processes);
            move |pid| {
                if let Err(e) = processes.record(lease, pid) {
                    eprintln!("x100: could not write down connection {lease}'s process: {e}");
                }
            }
        }),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn place(
    shared: &Shared,
    ctx: &Arc<ProjectCtx>,
    agent: AgentId,
    lease: Lease,
    task: Option<x100_core::id::TaskId>,
    harness_id: HarnessId,
    harness: &dyn Harness,
    dir: &Path,
) -> Result<Placed, String> {
    let requester = Requester {
        project: ctx.id,
        agent,
        lease,
        purpose: RunPurpose::Work,
    };
    let settings = (shared.settings)();
    let git = match ctx.git() {
        Some(git) if dir.join(".git").is_file() => {
            let run = ctx.store.log.with_state(|s| s.branch_run(lease.run, task));
            let branch = run.map_or_else(
                || crate::branches::branch(agent),
                |r| crate::branches::run_branch(agent, r),
            );
            let worktree = dir.to_path_buf();
            let uncontained = settings.run_without_sandbox;
            let placing = shared.sandboxes.placing();
            tokio::task::spawn_blocking(move || {
                git_private(&git, &worktree, &branch, uncontained, placing)
            })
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

pub(crate) fn git_private(
    git: &x100_store::git::Git,
    worktree: &Path,
    branch: &str,
    uncontained: bool,
    placing: x100_sandbox::Placing,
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
    let p = match placing {
        x100_sandbox::Placing::Bound => git.private_for(worktree, branch),
        x100_sandbox::Placing::InPlace => git.private_in_place(worktree, branch),
    }
    .map_err(|e| format!("the worktree's git could not be set up for its sandbox: {e}"))?;
    Ok(Some(x100_sandbox::GitPrivate {
        common: p.common,
        objects: p.objects,
        info: p.info,
        shared: p.shared,
        refs: p.refs,
        logs: p.logs,
        commondir: p.commondir,
        admin: p.admin,
        repository_objects: p.repository_objects,
    }))
}

pub(crate) fn provider_hosts(harness: &dyn Harness) -> Vec<String> {
    let mut hosts = harness.login_hosts();
    hosts.extend(harness.api_key().map(|k| k.host));
    hosts
}

pub(crate) fn api_key(
    shared: &Shared,
    ctx: &ProjectCtx,
    harness_id: x100_core::id::HarnessId,
    harness: &dyn Harness,
) -> Option<(String, String)> {
    let key = harness.api_key()?;
    let found = shared
        .daemon
        .with_state(|d| credential_for(d, ctx.id, harness_id, &key.host))?;
    Some((key.env, found.to_string()))
}

fn credential_for(
    d: &DaemonState,
    project: ProjectId,
    harness: HarnessId,
    host: &str,
) -> Option<CredentialRef> {
    if let Some(bound) = d.harness(harness).and_then(|h| h.credential) {
        return Some(bound);
    }
    d.credentials()
        .map(|r| &r.credential)
        .filter(|c| !d.settings().is_an_accounts_token(c.reference))
        .find(|c| {
            let in_project = match &c.scope.projects {
                Projects::All => true,
                Projects::Only(p) => p.contains(&project),
            };
            in_project && c.scope.hosts.iter().any(|h| h.eq_ignore_ascii_case(host))
        })
        .map(|c| c.reference)
}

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
        kind: harness.kind(),
        dir,
        files: harness.login_files(),
    })
}

#[cfg(test)]
mod credential_tests {
    use super::*;
    use x100_core::credential::{Credential, CredentialScope, VaultScope};
    use x100_core::event::{DaemonEvent, Envelope, Seq};
    use x100_core::harness::{HarnessAccount, HarnessAuth, HarnessProvider};
    use x100_core::party::Actor;
    use x100_core::settings::DaemonSetting;
    use x100_core::time::Timestamp;

    #[test]
    fn a_harness_with_no_key_of_its_own_never_takes_an_accounts_token() {
        let host = HarnessProvider::ClaudeCode.api_host();
        let (token, key) = (CredentialRef::from_u128(1), CredentialRef::from_u128(2));
        let (project, harness) = (ProjectId::from_u128(3), HarnessId::from_u128(4));
        let added = |reference| {
            DaemonEvent::CredentialAdded(Credential {
                reference,
                name: "of Claude Code".into(),
                scope: CredentialScope {
                    hosts: [host.to_owned()].into(),
                    commands: Default::default(),
                    projects: Projects::All,
                },
                vault: VaultScope::Global,
            })
        };
        let accounts =
            DaemonEvent::SettingChanged(DaemonSetting::HarnessAccounts(vec![HarnessAccount {
                id: HarnessId::from_u128(5),
                provider: HarnessProvider::ClaudeCode,
                label: None,
                auth: HarnessAuth::Token(token),
            }]));
        let mut state = DaemonState::default();
        let mut found = Vec::new();
        for (n, event) in (1..).zip([added(token), accounts, added(key)]) {
            let row = Envelope {
                seq: Seq(n),
                at: Timestamp::from_millis(n),
                by: Actor::Builder,
                event,
            };
            state.apply(&row).unwrap();
            found.push(credential_for(&state, project, harness, host));
        }
        assert_eq!(found, [Some(token), None, Some(key)]);
    }
}

#[cfg(test)]
mod carry_tests {
    use super::carry_session;

    const ID: &str = "3b0a1d2c-1111-4222-8333-944455556666";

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
