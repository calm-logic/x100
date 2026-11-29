//! Finding the harnesses on this machine and recording them in the daemon's log.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use x100_core::event::DaemonEvent;
use x100_core::harness::{
    Harness, HarnessAccount, HarnessAuth, HarnessKind, HarnessProvider, Login, Machine, PassedOver,
};
use x100_core::id::{CredentialRef, HarnessId, MachineId};
use x100_core::party::Actor;
use x100_core::time::Clock;
use x100_drivers::antigravity::{
    Antigravity, AntigravityConfig, AntigravityLogin, AntigravityLoginConfig,
};
use x100_drivers::claude::{ClaudeCode, ClaudeCodeConfig, ClaudeTerminal, ClaudeTerminalConfig};
use x100_drivers::codex::{Codex, CodexConfig, CodexTerminal, CodexTerminalConfig};
use x100_drivers::fake::{DaemonTools, FakeHarness};
use x100_orch::new_id;
use x100_store::DaemonLog;

use crate::config::Config;
use crate::error::Error;

/// The harnesses this run can start, by the id the daemon's log gives each, the one machine, and
/// what a sandbox must show for those harnesses to run in it.
pub struct Found {
    pub harnesses: HashMap<HarnessId, Arc<dyn x100_drivers::Harness>>,
    pub machine: MachineId,
    pub programs: Vec<PathBuf>,
    /// The programs whose models are to be asked again, each by the harness to ask it through.
    /// Discovery itself asks none: see [`crate::methods::daemon::probe`].
    pub stale: Vec<Stale>,
}

/// A program whose cached models are not fresh, and the registered harness of it whose drivers'
/// sandbox and login the probe takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stale {
    pub provider: HarnessProvider,
    pub program: PathBuf,
    pub harness: HarnessId,
}

/// A harness this run can start, with its stable id (for builder-connected accounts), optional
/// login directory, label, and bound API-key credential.
struct Candidate {
    id: Option<HarnessId>,
    harness: Arc<dyn x100_drivers::Harness>,
    login: Option<Login>,
    label: Option<String>,
    credential: Option<CredentialRef>,
    /// The program to ask for its models through this harness, its cached list being stale.
    probe: Option<(HarnessProvider, PathBuf)>,
}

/// `sandbox` is why no sandbox can be made here, if none can: then every harness is passed over
/// with that reason, unless the builder's `run_without_sandbox` setting is on, so no driver runs
/// uncontained without the builder having said so.
pub fn discover(
    config: &Config,
    log: &DaemonLog,
    tools: Arc<dyn DaemonTools>,
    sandbox: Option<&str>,
) -> Result<Found, Error> {
    discover_with_refresh(config, log, tools, sandbox, false)
}

/// Like [`discover`], but when `refresh_models` is true, every program's models are stale
/// whatever the cache's age, so the next probe asks each again.
pub fn discover_with_refresh(
    config: &Config,
    log: &DaemonLog,
    tools: Arc<dyn DaemonTools>,
    sandbox: Option<&str>,
    refresh_models: bool,
) -> Result<Found, Error> {
    let accounts = log.with_state(|d| d.settings().accounts.clone());
    let (candidates, mut passed_over, programs) = match &config.scripts_dir {
        Some(dir) => {
            let program = fake_program(config)?;
            // The toolchain too, as on real harnesses, so a sandbox's builds run the same way.
            let mut shown = vec![program.clone(), dir.clone()];
            shown.extend(crate::contain::toolchain());
            let mut out = fakes(config, &program, dir, tools)?;
            let mut extra_passed = Vec::new();
            let empty_models = HashMap::new();
            for account in &accounts {
                match build_account(config, account, &empty_models) {
                    Ok(c) => out.push(c),
                    Err(p) => extra_passed.push(p),
                }
            }
            if !accounts.is_empty() {
                shown.extend(crate::contain::programs(
                    &["claude", "codex", "agy", "node"],
                    &[],
                ));
            }
            (out, extra_passed, shown)
        }
        None => {
            let (candidates, passed_over) = real(config, &accounts, refresh_models);
            let shown = crate::contain::programs(&["claude", "codex", "agy", "node"], &[]);
            (candidates, passed_over, shown)
        }
    };
    let uncontained = log.with_state(|d| d.settings().run_without_sandbox);
    let candidates = match sandbox {
        Some(why) if !uncontained => {
            passed_over.extend(candidates.iter().map(|c| PassedOver {
                kind: c.harness.kind(),
                why: format!(
                    "no sandbox can be made on this machine, so no driver is started: {why}. \
                     The daemon setting run_without_sandbox runs drivers without one, which is \
                     unsafe"
                ),
            }));
            Vec::new()
        }
        _ => candidates,
    };
    for p in &passed_over {
        eprintln!("x100d: {:?} is not registered: {}", p.kind, p.why);
    }
    let mut found = HashMap::new();
    // Appended together after the loop, so a crash during discovery leaves the log as it was.
    let mut events = Vec::new();
    let mut stale = Vec::new();
    for Candidate {
        id: fixed_id,
        harness,
        login,
        label,
        credential,
        probe,
    } in candidates
    {
        let record = Harness {
            // Replaced below by the id the log already has for this harness, if it has one.
            id: fixed_id.unwrap_or_else(|| new_id(&*config.clock, HarnessId::new)),
            kind: harness.kind(),
            support: harness.supports(),
            models: harness.models(),
            login,
            label,
            credential,
        };
        let known = log.with_state(|s| match fixed_id {
            Some(id) => s.harness(id).cloned(),
            None => s
                .harnesses()
                .find(|h| {
                    h.kind == record.kind
                        && h.credential.is_none()
                        && (h.login == record.login
                            || (record.login.is_some()
                                && h.label.is_none()
                                && !accounts.iter().any(|a| a.id == h.id)))
                })
                .cloned(),
        });
        let id = match known {
            None => {
                events.push((Actor::Daemon, DaemonEvent::HarnessAdded(record.clone())));
                record.id
            }
            Some(old) => {
                let record = Harness {
                    id: old.id,
                    ..record
                };
                if record != old {
                    events.push((Actor::Daemon, DaemonEvent::HarnessUpdated(record)));
                }
                old.id
            }
        };
        if let Some((provider, program)) = probe {
            stale.push(Stale {
                provider,
                program,
                harness: id,
            });
        }
        found.insert(id, harness);
    }
    let mut ids: Vec<HarnessId> = found.keys().copied().collect();
    ids.sort();
    let machine = match log.with_state(|s| s.machines().next().cloned()) {
        Some(m) => {
            if m.harnesses != ids || m.passed_over != passed_over {
                events.push((
                    Actor::Daemon,
                    DaemonEvent::MachineHarnessesSet {
                        machine: m.id,
                        harnesses: ids,
                        passed_over,
                    },
                ));
            }
            m.id
        }
        None => {
            let id = new_id(&*config.clock, MachineId::new);
            events.push((
                Actor::Daemon,
                DaemonEvent::MachineAdded(Machine {
                    id,
                    name: "local".into(),
                    harnesses: ids,
                    cap: 16,
                    passed_over,
                }),
            ));
            id
        }
    };
    log.append_all(events)?;
    Ok(Found {
        harnesses: found,
        machine,
        programs,
        stale,
    })
}

fn fake_program(config: &Config) -> Result<PathBuf, Error> {
    Ok(match &config.fake_program {
        Some(p) => p.clone(),
        None => std::env::current_exe()
            .map_err(Error::Io)?
            .with_file_name("x100d-fake-harness"),
    })
}

fn fakes(
    config: &Config,
    program: &Path,
    dir: &Path,
    tools: Arc<dyn DaemonTools>,
) -> Result<Vec<Candidate>, Error> {
    let mut scripts: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(Error::Io)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    scripts.sort();
    scripts
        .into_iter()
        .map(|script| {
            FakeHarness::new(
                program,
                &script,
                Arc::clone(&config.clock),
                Some(Arc::clone(&tools)),
            )
            .map(|h| Candidate {
                id: None,
                harness: Arc::new(h),
                login: None,
                label: None,
                credential: None,
                probe: None,
            })
            .map_err(|e| Error::Script(script, e.to_string()))
        })
        .collect()
}

/// The login a terminal or login-based harness runs on, if its directory exists. The daemon looks
/// only at the directory, never at a file in it.
fn login(kind: HarnessKind, dir: Option<&Path>) -> Result<Login, PassedOver> {
    let passed = |why: String| PassedOver {
        kind: kind.clone(),
        why,
    };
    let dir =
        dir.ok_or_else(|| passed("no home directory is known to look for a login in".into()))?;
    if dir.is_dir() {
        Ok(Login(dir.display().to_string()))
    } else {
        Err(passed(format!(
            "no login at {}: sign in by running the program yourself once, then rescan",
            dir.display()
        )))
    }
}

/// Builds a driver harness for one builder-connected provider account.
fn build_account(
    config: &Config,
    account: &HarnessAccount,
    discovered: &HashMap<HarnessProvider, Vec<x100_core::harness::ModelOffer>>,
) -> Result<Candidate, PassedOver> {
    let clock: Arc<dyn Clock> = Arc::clone(&config.clock);
    let is_login = matches!(account.auth, HarnessAuth::Login(_));
    let kind = account.provider.kind(is_login);
    let bin = match account.provider {
        HarnessProvider::ClaudeCode => "claude",
        HarnessProvider::Codex => "codex",
        HarnessProvider::Antigravity => "agy",
    };
    let program = match on_path(bin) {
        Some(p) => p,
        None if config.scripts_dir.is_some() => PathBuf::from(bin),
        None => {
            return Err(PassedOver {
                kind,
                why: format!("`{bin}` is not on PATH"),
            });
        }
    };
    let provider_models = discovered.get(&account.provider);
    match &account.auth {
        HarnessAuth::Login(dir) => {
            if !Path::new(&dir.0).is_dir() {
                return Err(PassedOver {
                    kind,
                    why: format!("login directory {} does not exist", dir.0),
                });
            }
            let harness: Arc<dyn x100_drivers::Harness> = match account.provider {
                HarnessProvider::ClaudeCode => {
                    let mut c = ClaudeTerminalConfig::new();
                    c.program = program;
                    c.base_url = config.claude_base_url.clone();
                    if let Some(models) = provider_models {
                        c.models = models.clone();
                    }
                    Arc::new(ClaudeTerminal::new(c, clock))
                }
                HarnessProvider::Codex => {
                    let mut c = CodexTerminalConfig::new();
                    c.program = resolve_program(program);
                    c.base_url = config.codex_base_url.clone();
                    if let Some(models) = provider_models {
                        c.models = models.clone();
                    }
                    Arc::new(CodexTerminal::new(c, clock))
                }
                HarnessProvider::Antigravity => {
                    let mut c = AntigravityLoginConfig::new();
                    c.program = program;
                    c.base_url = config.antigravity_base_url.clone();
                    if let Some(models) = provider_models {
                        c.models = models.clone();
                    }
                    Arc::new(AntigravityLogin::new(c, clock))
                }
            };
            Ok(Candidate {
                id: Some(account.id),
                harness,
                login: Some(dir.clone()),
                label: account.label.clone(),
                credential: None,
                probe: None,
            })
        }
        HarnessAuth::ApiKey(cred) => {
            let harness: Arc<dyn x100_drivers::Harness> = match account.provider {
                HarnessProvider::ClaudeCode => {
                    let mut c = ClaudeCodeConfig::new();
                    c.program = program;
                    c.base_url = config.claude_base_url.clone();
                    if let Some(models) = provider_models {
                        c.models = models.clone();
                    }
                    Arc::new(ClaudeCode::new(c, clock))
                }
                HarnessProvider::Codex => {
                    let mut c = CodexConfig::new();
                    c.program = resolve_program(program);
                    if let Some(url) = &config.codex_base_url {
                        c.base_url = url.clone();
                    }
                    if let Some(models) = provider_models {
                        c.models = models.clone();
                    }
                    Arc::new(Codex::new(c, clock))
                }
                HarnessProvider::Antigravity => {
                    let mut c = AntigravityConfig::new();
                    c.program = program;
                    c.base_url = config.antigravity_base_url.clone();
                    if let Some(models) = provider_models {
                        c.models = x100_drivers::catalog::filter_antigravity_api_models(models);
                    }
                    Arc::new(Antigravity::new(c, clock))
                }
            };
            Ok(Candidate {
                id: Some(account.id),
                harness,
                login: None,
                label: account.label.clone(),
                credential: Some(*cred),
                probe: None,
            })
        }
    }
}

/// Claude Code, Codex and Antigravity when their programs are on the path, plus every
/// builder-connected provider account. Models and effort levels are what each installed binary
/// last listed, cached on disk under the daemon's data directory, or the static catalogs; no
/// program is run here. A stale list is asked again through the harness on the builder's
/// default login if there is one, else the one on a key, in a sandbox (PRD-87).
fn real(
    config: &Config,
    accounts: &[HarnessAccount],
    refresh_models: bool,
) -> (Vec<Candidate>, Vec<PassedOver>) {
    let clock: Arc<dyn Clock> = Arc::clone(&config.clock);
    let (mut out, mut passed_over) = (Vec::new(), Vec::new());
    let has_account_login = |provider: HarnessProvider, dir: &Login| {
        accounts
            .iter()
            .any(|a| a.provider == provider && matches!(&a.auth, HarnessAuth::Login(l) if l == dir))
    };
    let mut add = |harness: Arc<dyn x100_drivers::Harness>, login| {
        out.push(Candidate {
            id: None,
            harness,
            login,
            label: None,
            credential: None,
            probe: None,
        });
    };

    let claude_bin = on_path("claude");
    let codex_bin = on_path("codex").map(resolve_program);
    let agy_bin = on_path("agy");

    let claude_login = login(
        HarnessKind::ClaudeCodeTerminal,
        config.claude_login.as_deref(),
    );
    let codex_login = login(HarnessKind::CodexTerminal, config.codex_login.as_deref());
    let agy_login = login(
        HarnessKind::AntigravityLogin,
        config.antigravity_login.as_deref(),
    );
    let installed: Vec<(HarnessProvider, PathBuf)> = [
        (HarnessProvider::ClaudeCode, &claude_bin),
        (HarnessProvider::Codex, &codex_bin),
        (HarnessProvider::Antigravity, &agy_bin),
    ]
    .into_iter()
    .filter_map(|(provider, bin)| bin.clone().map(|b| (provider, b)))
    .collect();
    let cache_path = config.data_dir.join("model-cache.json");
    let known = x100_drivers::catalog::known(&cache_path, &installed, refresh_models);
    let discovered: HashMap<HarnessProvider, Vec<x100_core::harness::ModelOffer>> =
        known.iter().map(|(p, k)| (*p, k.models.clone())).collect();
    if let Some(program) = claude_bin {
        let models = discovered.get(&HarnessProvider::ClaudeCode);
        let mut c = ClaudeCodeConfig::new();
        c.program = program.clone();
        c.base_url = config.claude_base_url.clone();
        if let Some(m) = models {
            c.models = m.clone();
        }
        add(Arc::new(ClaudeCode::new(c, Arc::clone(&clock))), None);
        match claude_login {
            Ok(l) => {
                if !has_account_login(HarnessProvider::ClaudeCode, &l) {
                    let mut c = ClaudeTerminalConfig::new();
                    c.program = program;
                    c.base_url = config.claude_base_url.clone();
                    if let Some(m) = models {
                        c.models = m.clone();
                    }
                    add(
                        Arc::new(ClaudeTerminal::new(c, Arc::clone(&clock))),
                        Some(l),
                    );
                }
            }
            Err(p) => passed_over.push(p),
        }
    }
    if let Some(program) = codex_bin {
        let models = discovered.get(&HarnessProvider::Codex);
        let mut c = CodexConfig::new();
        c.program = program.clone();
        if let Some(url) = &config.codex_base_url {
            c.base_url = url.clone();
        }
        if let Some(m) = models {
            c.models = m.clone();
        }
        add(Arc::new(Codex::new(c, Arc::clone(&clock))), None);
        match codex_login {
            Ok(l) => {
                if !has_account_login(HarnessProvider::Codex, &l) {
                    let mut c = CodexTerminalConfig::new();
                    c.program = program;
                    c.base_url = config.codex_base_url.clone();
                    if let Some(m) = models {
                        c.models = m.clone();
                    }
                    add(Arc::new(CodexTerminal::new(c, Arc::clone(&clock))), Some(l));
                }
            }
            Err(p) => passed_over.push(p),
        }
    }
    if let Some(program) = agy_bin {
        let models = discovered.get(&HarnessProvider::Antigravity);
        let mut c = AntigravityConfig::new();
        c.program = program.clone();
        c.base_url = config.antigravity_base_url.clone();
        if let Some(m) = models {
            c.models = x100_drivers::catalog::filter_antigravity_api_models(m);
        }
        add(Arc::new(Antigravity::new(c, Arc::clone(&clock))), None);
        match agy_login {
            Ok(l) => {
                if !has_account_login(HarnessProvider::Antigravity, &l) {
                    let mut c = AntigravityLoginConfig::new();
                    c.program = program;
                    c.base_url = config.antigravity_base_url.clone();
                    if let Some(m) = models {
                        c.models = m.clone();
                    }
                    add(Arc::new(AntigravityLogin::new(c, clock)), Some(l));
                }
            }
            Err(p) => passed_over.push(p),
        }
    }
    // A stale list is asked through the provider's last harness found here: the one on the
    // builder's login, which is added after the one on a key.
    for (provider, program) in &installed {
        if known.get(provider).is_some_and(|k| k.stale)
            && let Some(c) = out
                .iter_mut()
                .rev()
                .find(|c| c.harness.kind().provider() == Some(*provider))
        {
            c.probe = Some((*provider, program.clone()));
        }
    }
    for account in accounts {
        match build_account(config, account, &discovered) {
            Ok(c) => out.push(c),
            Err(p) => passed_over.push(p),
        }
    }
    (out, passed_over)
}

/// Follows symlinks on a discovered harness binary so executables that look for sibling helpers
/// next to `/proc/self/exe` (such as Codex's `codex-code-mode-host`) start from their real install
/// directory even under bind-mounted container sandboxes.
fn resolve_program(program: PathBuf) -> PathBuf {
    program.canonicalize().unwrap_or(program)
}

use crate::contain::on_path;
