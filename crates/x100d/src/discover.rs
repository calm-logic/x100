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
use x100_harness::antigravity::{
    Antigravity, AntigravityConfig, AntigravityLogin, AntigravityLoginConfig,
};
use x100_harness::claude::{ClaudeCode, ClaudeCodeConfig, ClaudeTerminal, ClaudeTerminalConfig};
use x100_harness::codex::{Codex, CodexConfig, CodexTerminal, CodexTerminalConfig};
use x100_harness::fake::{DaemonTools, FakeHarness};
use x100_orch::new_id;
use x100_store::DaemonLog;

use crate::config::Config;
use crate::error::Error;

pub struct Found {
    pub harnesses: HashMap<HarnessId, Arc<dyn x100_harness::Harness>>,
    pub machine: MachineId,
    pub programs: Vec<PathBuf>,
    pub silent: Vec<x100_harness::catalog::Silent>,
}

#[derive(Debug, Clone, Copy)]
pub struct Ask {
    pub again: bool,
    pub patience: std::time::Duration,
}

impl Ask {
    pub const FIRST: Ask = Ask {
        again: false,
        patience: x100_harness::catalog::PROBE_TIMEOUT,
    };
    pub const ALL_AGAIN: Ask = Ask {
        again: true,
        ..Ask::FIRST
    };
    pub const THE_SILENT_PATIENTLY: Ask = Ask {
        again: false,
        patience: std::time::Duration::from_secs(60),
    };
}

struct Candidate {
    id: Option<HarnessId>,
    harness: Arc<dyn x100_harness::Harness>,
    login: Option<Login>,
    label: Option<String>,
    credential: Option<CredentialRef>,
}

pub fn discover(
    config: &Config,
    log: &DaemonLog,
    tools: Arc<dyn DaemonTools>,
    sandbox: Option<&str>,
) -> Result<Found, Error> {
    discover_asking(config, log, tools, sandbox, Ask::FIRST, &|| false)
}

pub fn discover_asking(
    config: &Config,
    log: &DaemonLog,
    tools: Arc<dyn DaemonTools>,
    sandbox: Option<&str>,
    ask: Ask,
    given_up: &(dyn Fn() -> bool + Sync),
) -> Result<Found, Error> {
    let (accounts, uncontained) = log.with_state(|d| {
        (
            d.settings().accounts.clone(),
            d.settings().run_without_sandbox,
        )
    });
    let in_keychain = cfg!(target_os = "macos") && !uncontained;
    let mut silent = Vec::new();
    let (candidates, mut passed_over, programs) = match &config.scripts_dir {
        Some(dir) => {
            let program = fake_program(config)?;
            let mut shown = vec![program.clone(), dir.clone()];
            shown.extend(crate::contain::toolchain());
            let mut out = fakes(config, &program, dir, tools)?;
            let mut extra_passed = Vec::new();
            let empty_models = HashMap::new();
            for account in &accounts {
                match build_account(config, account, &empty_models, in_keychain) {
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
            let (candidates, passed_over, unanswered) =
                real(config, &accounts, ask, given_up, in_keychain);
            silent = unanswered;
            let shown = crate::contain::programs(&["claude", "codex", "agy", "node"], &[]);
            (candidates, passed_over, shown)
        }
    };
    let candidates = match sandbox {
        Some(why) if !uncontained => {
            passed_over.extend(candidates.iter().map(|c| PassedOver {
                kind: c.harness.kind(),
                why: format!(
                    "no sandbox can be made on this machine, so no connection is started: {why}. \
                     The daemon setting run_without_sandbox runs connections without one, which is \
                     unsafe"
                ),
            }));
            Vec::new()
        }
        _ => candidates,
    };
    for s in silent.iter().filter(|_| !given_up()) {
        eprintln!(
            "x100d: {} did not say within {} s which models it offers: {}",
            s.program.display(),
            ask.patience.as_secs(),
            match s.earlier_list {
                true => "using the list it gave before",
                false => "using the list built into x100, which may be older",
            }
        );
    }
    for p in &passed_over {
        eprintln!("x100d: {:?} is not registered: {}", p.kind, p.why);
    }
    let mut found = HashMap::new();
    let mut events = Vec::new();
    for Candidate {
        id: fixed_id,
        harness,
        login,
        label,
        credential,
    } in candidates
    {
        let record = Harness {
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
        found.insert(id, harness);
    }
    let mut ids: Vec<HarnessId> = found.keys().copied().collect();
    ids.sort();
    let machine = match log.with_state(|s| s.here().cloned()) {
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
                    reach: x100_core::machine::Reach::Here,
                    risk_floor: x100_core::action::Risk::Low,
                    health: None,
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
        silent,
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
            })
            .map_err(|e| Error::Script(script, e.to_string()))
        })
        .collect()
}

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

fn claude_login(dir: Option<&Path>, in_keychain: bool) -> Result<Login, PassedOver> {
    if in_keychain {
        return Err(PassedOver {
            kind: HarnessKind::ClaudeCodeTerminal,
            why: "on macOS an agent's sandbox cannot read Claude Code's login, which is in the \
                  Keychain: run `claude setup-token` in a terminal, then connect Claude Code in \
                  Settings with the token it prints"
                .into(),
        });
    }
    login(HarnessKind::ClaudeCodeTerminal, dir)
}

fn build_account(
    config: &Config,
    account: &HarnessAccount,
    discovered: &HashMap<HarnessProvider, Vec<x100_core::harness::ModelOffer>>,
    in_keychain: bool,
) -> Result<Candidate, PassedOver> {
    let clock: Arc<dyn Clock> = Arc::clone(&config.clock);
    let in_terminal = !matches!(account.auth, HarnessAuth::ApiKey(_));
    let kind = account.provider.kind(in_terminal);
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
            if account.provider == HarnessProvider::ClaudeCode {
                claude_login(Some(Path::new(&dir.0)), in_keychain)?;
            }
            if !Path::new(&dir.0).is_dir() {
                return Err(PassedOver {
                    kind,
                    why: format!("login directory {} does not exist", dir.0),
                });
            }
            let harness: Arc<dyn x100_harness::Harness> = match account.provider {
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
            })
        }
        HarnessAuth::ApiKey(cred) => {
            let harness: Arc<dyn x100_harness::Harness> = match account.provider {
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
                        c.models = x100_harness::catalog::filter_antigravity_api_models(models);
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
            })
        }
        HarnessAuth::Token(cred) => {
            if account.provider != HarnessProvider::ClaudeCode {
                return Err(PassedOver {
                    kind,
                    why: format!("{} does not run on a token", account.provider.name()),
                });
            }
            let mut c = ClaudeTerminalConfig::new();
            c.program = program;
            c.base_url = config.claude_base_url.clone();
            c.token = true;
            if let Some(models) = provider_models {
                c.models = models.clone();
            }
            Ok(Candidate {
                id: Some(account.id),
                harness: Arc::new(ClaudeTerminal::new(c, clock)),
                login: None,
                label: account.label.clone(),
                credential: Some(*cred),
            })
        }
    }
}

fn real(
    config: &Config,
    accounts: &[HarnessAccount],
    ask: Ask,
    given_up: &(dyn Fn() -> bool + Sync),
    in_keychain: bool,
) -> (
    Vec<Candidate>,
    Vec<PassedOver>,
    Vec<x100_harness::catalog::Silent>,
) {
    let clock: Arc<dyn Clock> = Arc::clone(&config.clock);
    let (mut out, mut passed_over) = (Vec::new(), Vec::new());
    let has_account_login = |provider: HarnessProvider, dir: &Login| {
        accounts
            .iter()
            .any(|a| a.provider == provider && matches!(&a.auth, HarnessAuth::Login(l) if l == dir))
    };
    let mut add = |harness: Arc<dyn x100_harness::Harness>, login| {
        out.push(Candidate {
            id: None,
            harness,
            login,
            label: None,
            credential: None,
        });
    };

    let claude_bin = on_path("claude");
    let codex_bin = on_path("codex").map(resolve_program);
    let agy_bin = on_path("agy");

    let on_token = accounts
        .iter()
        .any(|a| matches!(a.auth, HarnessAuth::Token(_)));
    let claude_login = claude_login(config.claude_login.as_deref(), in_keychain);
    let codex_login = login(HarnessKind::CodexTerminal, config.codex_login.as_deref());
    let agy_login = login(
        HarnessKind::AntigravityLogin,
        config.antigravity_login.as_deref(),
    );
    let probe_home = |logged_in: bool| (!logged_in).then(|| config.data_dir.join("probe-home"));
    let mut to_probe: Vec<x100_harness::catalog::Probe> = Vec::new();
    for (provider, bin, logged_in) in [
        (
            HarnessProvider::ClaudeCode,
            &claude_bin,
            claude_login.is_ok(),
        ),
        (HarnessProvider::Codex, &codex_bin, codex_login.is_ok()),
        (HarnessProvider::Antigravity, &agy_bin, agy_login.is_ok()),
    ] {
        if let Some(program) = bin {
            to_probe.push(x100_harness::catalog::Probe {
                provider,
                program: program.clone(),
                home: probe_home(logged_in),
            });
        }
    }
    let cache_path = config.data_dir.join("model-cache.json");
    let x100_harness::catalog::Discovered {
        models: discovered,
        silent,
    } = x100_harness::catalog::discover_all(
        &cache_path,
        &to_probe,
        ask.again,
        x100_harness::catalog::Patience {
            at_most: ask.patience,
            given_up,
        },
    );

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
            Err(_) if on_token => {}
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
            c.models = x100_harness::catalog::filter_antigravity_api_models(m);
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
    for account in accounts {
        match build_account(config, account, &discovered, in_keychain) {
            Ok(c) => out.push(c),
            Err(p) => passed_over.push(p),
        }
    }
    (out, passed_over, silent)
}

fn resolve_program(program: PathBuf) -> PathBuf {
    program.canonicalize().unwrap_or(program)
}

use crate::contain::on_path;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_claude_login_in_the_keychain_is_passed_over_and_a_token_is_not() {
        let data = tempfile::tempdir().unwrap();
        let mut config = Config::new(data.path());
        config.scripts_dir = Some(data.path().to_path_buf());
        let account = |provider, auth| HarnessAccount {
            id: HarnessId::from_u128(1),
            provider,
            label: None,
            auth,
        };
        let build = |provider, auth, in_keychain| {
            build_account(
                &config,
                &account(provider, auth),
                &HashMap::new(),
                in_keychain,
            )
        };
        let claude = HarnessProvider::ClaudeCode;
        let login = || HarnessAuth::Login(Login(data.path().display().to_string()));
        let token = CredentialRef::from_u128(2);

        let passed = build(claude, login(), true).err().unwrap();
        assert_eq!(passed.kind, HarnessKind::ClaudeCodeTerminal);
        assert!(passed.why.contains("claude setup-token"), "{}", passed.why);
        assert!(build(claude, login(), false).is_ok());
        assert!(build(HarnessProvider::Codex, login(), true).is_ok());

        let on_token = build(claude, HarnessAuth::Token(token), true).ok().unwrap();
        assert_eq!(on_token.harness.kind(), HarnessKind::ClaudeCodeTerminal);
        assert_eq!((on_token.login, on_token.credential), (None, Some(token)));
        assert!(build(HarnessProvider::Codex, HarnessAuth::Token(token), true).is_err());
    }
}
