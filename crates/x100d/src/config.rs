use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;

use x100_core::time::{Clock, FakeClock, Timestamp};
use x100_jobs::SystemClock;

pub const MAX_LINE: usize = 16 * 1024 * 1024;
const PHONE_PING_EVERY: std::time::Duration = std::time::Duration::from_secs(30);
const PHONE_PONG_WITHIN: std::time::Duration = std::time::Duration::from_secs(15);

pub const QUEUE_CAPACITY: usize = 4096;

pub const LAG_AFTER: std::time::Duration = std::time::Duration::from_secs(10);
pub const SUBSCRIBE_RESPONSE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
pub const UPGRADE_CHECK: std::time::Duration = std::time::Duration::from_secs(30);
pub const SANDBOX_RECHECK: std::time::Duration = std::time::Duration::from_secs(30);

pub const COMPUTER_LOOK_EVERY: std::time::Duration = std::time::Duration::from_secs(10);

pub const DATA_DIR_ENV: &str = "X100_DATA_DIR";
pub const PROJECTS_ROOT_ENV: &str = "X100_PROJECTS_ROOT";
pub const SCRIPTS_ENV: &str = "X100_FAKE_SCRIPTS";
pub const FAKE_PROGRAM_ENV: &str = "X100_FAKE_HARNESS";
pub const CLAUDE_LOGIN_ENV: &str = "X100_CLAUDE_LOGIN";
pub const CODEX_LOGIN_ENV: &str = "X100_CODEX_LOGIN";
pub const ANTIGRAVITY_LOGIN_ENV: &str = "X100_ANTIGRAVITY_LOGIN";
pub const CLAUDE_BASE_URL_ENV: &str = "ANTHROPIC_BASE_URL";
pub const CODEX_BASE_URL_ENV: &str = "OPENAI_BASE_URL";
pub const ANTIGRAVITY_BASE_URL_ENV: &str = "GOOGLE_GEMINI_BASE_URL";
pub const SANDBOX_ENV: &str = "X100_SANDBOX";
pub const SANDBOX_HELPER_ENV: &str = "X100_SANDBOX_HELPER";
pub const ORCHESTRATE_HELPER_ENV: &str = "X100_ORCHESTRATE_HELPER";
pub const NO_KEYCHAIN_ENV: &str = "X100_NO_KEYCHAIN";
pub const PROXY_RESOLVE_ENV: &str = "X100_PROXY_RESOLVE";
pub const PROXY_UPSTREAM_CA_ENV: &str = "X100_PROXY_UPSTREAM_CA";
pub const DOCKER_ENV: &str = "X100_DOCKER";
pub const SSH_PROGRAMS_ENV: &str = "X100_SSH_PROGRAMS";
pub const GLAB_ENV: &str = "X100_GLAB";
pub const GH_ENV: &str = "X100_GH";
pub const GIT_BASE_ENV: &str = "X100_GITHUB_GIT_BASE";
pub const GITHUB_CLIENT_ID_ENV: &str = "X100_GITHUB_CLIENT_ID";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxKind {
    Bubblewrap,
    Docker,
    Podman,
    #[cfg(target_os = "macos")]
    Seatbelt,
}

const SANDBOX_NAMES: &str = if cfg!(target_os = "macos") {
    "bubblewrap, docker, podman or seatbelt"
} else {
    "bubblewrap, docker or podman"
};

impl SandboxKind {
    pub fn default_here() -> Self {
        if cfg!(target_os = "linux") {
            SandboxKind::Bubblewrap
        } else {
            SandboxKind::Docker
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "bubblewrap" => SandboxKind::Bubblewrap,
            "docker" => SandboxKind::Docker,
            "podman" => SandboxKind::Podman,
            #[cfg(target_os = "macos")]
            "seatbelt" => SandboxKind::Seatbelt,
            _ => return None,
        })
    }
}

#[derive(Clone)]
pub struct Config {
    pub data_dir: PathBuf,
    pub projects_root: PathBuf,
    pub scripts_dir: Option<PathBuf>,
    pub fake_program: Option<PathBuf>,
    pub max_line: usize,
    pub queue_capacity: usize,
    pub lag_after: std::time::Duration,
    pub subscribe_response_timeout: std::time::Duration,
    pub phone_ping_every: std::time::Duration,
    pub computer_look_every: std::time::Duration,
    pub phone_pong_within: std::time::Duration,
    pub clock: Arc<dyn Clock>,
    pub fake_clock: Option<FakeClock>,
    pub wait_hold: std::time::Duration,
    pub upgrade_check: std::time::Duration,
    pub sandbox_recheck: std::time::Duration,
    pub upgraded_from: Option<String>,
    pub claude_login: Option<PathBuf>,
    pub codex_login: Option<PathBuf>,
    pub antigravity_login: Option<PathBuf>,
    pub claude_base_url: Option<String>,
    pub codex_base_url: Option<String>,
    pub antigravity_base_url: Option<String>,
    pub sandbox: SandboxKind,
    pub sandbox_helper: Option<PathBuf>,
    pub orchestrate_helper: Option<PathBuf>,
    pub no_keychain: bool,
    pub proxy_resolve: std::collections::HashMap<String, x100_vault::Resolved>,
    pub proxy_upstream_ca: Option<PathBuf>,
    pub docker: PathBuf,
    pub gh: PathBuf,
    pub glab: PathBuf,
    pub ssh_programs: Option<PathBuf>,
    pub github_git_base: String,
    pub github_client_id: Option<String>,
}

impl Config {
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        Self {
            data_dir: data_dir.into(),
            projects_root: projects_root(home),
            scripts_dir: None,
            fake_program: None,
            max_line: MAX_LINE,
            queue_capacity: QUEUE_CAPACITY,
            lag_after: LAG_AFTER,
            subscribe_response_timeout: SUBSCRIBE_RESPONSE_TIMEOUT,
            phone_ping_every: PHONE_PING_EVERY,
            computer_look_every: COMPUTER_LOOK_EVERY,
            phone_pong_within: PHONE_PONG_WITHIN,
            clock: Arc::new(SystemClock),
            fake_clock: None,
            wait_hold: x100_orch::WAIT_HOLD,
            upgrade_check: UPGRADE_CHECK,
            sandbox_recheck: SANDBOX_RECHECK,
            upgraded_from: None,
            claude_login: home_dir(".claude", |k| std::env::var_os(k)),
            codex_login: home_dir(".codex", |k| std::env::var_os(k)),
            antigravity_login: home_dir(".gemini/antigravity-cli", |k| std::env::var_os(k)),
            claude_base_url: None,
            codex_base_url: None,
            antigravity_base_url: None,
            sandbox: SandboxKind::default_here(),
            sandbox_helper: None,
            orchestrate_helper: None,
            no_keychain: false,
            proxy_resolve: std::collections::HashMap::new(),
            proxy_upstream_ca: None,
            docker: PathBuf::from("docker"),
            glab: PathBuf::from("glab"),
            gh: PathBuf::from("gh"),
            ssh_programs: None,
            github_git_base: "https://github.com".into(),
            github_client_id: None,
        }
    }

    pub fn socket_path(&self) -> PathBuf {
        self.data_dir.join("x100d.sock")
    }

    pub fn from_args(
        args: impl IntoIterator<Item = OsString>,
        env: impl Fn(&str) -> Option<OsString>,
    ) -> Result<Self, String> {
        let (mut data, mut scripts, mut fake, mut clock) = (None, None, None, None);
        let (mut claude, mut codex, mut antigravity, mut root) = (None, None, None, None);
        let (mut sandbox, mut helper, mut hold) = (None, None, None);
        let mut orchestrate = None;
        let (mut check, mut upgraded) = (None, None);
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let slot = match arg.to_str() {
                Some("--data-dir") => &mut data,
                Some("--projects-root") => &mut root,
                Some("--scripts-dir") => &mut scripts,
                Some("--fake-harness") => &mut fake,
                Some("--fake-clock") => &mut clock,
                Some("--claude-login") => &mut claude,
                Some("--codex-login") => &mut codex,
                Some("--antigravity-login") => &mut antigravity,
                Some("--sandbox") => &mut sandbox,
                Some("--sandbox-helper") => &mut helper,
                Some("--orchestrate-helper") => &mut orchestrate,
                Some("--wait-hold-secs") => &mut hold,
                Some("--upgrade-check-ms") => &mut check,
                Some("--upgraded-from") => &mut upgraded,
                _ => return Err(format!("unknown argument {arg:?}")),
            };
            let value = args
                .next()
                .ok_or_else(|| format!("{arg:?} needs a value"))?;
            *slot = Some(value);
        }
        let data_dir = data
            .map(PathBuf::from)
            .or_else(|| env(DATA_DIR_ENV).map(PathBuf::from))
            .or_else(default_data_dir)
            .ok_or("no data directory: set --data-dir or X100_DATA_DIR")?;
        let mut config = Config::new(data_dir);
        config.projects_root = root
            .or_else(|| env(PROJECTS_ROOT_ENV))
            .map(PathBuf::from)
            .unwrap_or_else(|| projects_root(env("HOME").map(PathBuf::from)));
        config.scripts_dir = scripts
            .map(PathBuf::from)
            .or_else(|| env(SCRIPTS_ENV).map(PathBuf::from));
        config.fake_program = fake
            .map(PathBuf::from)
            .or_else(|| env(FAKE_PROGRAM_ENV).map(PathBuf::from));
        config.claude_login = claude
            .or_else(|| env(CLAUDE_LOGIN_ENV))
            .map(PathBuf::from)
            .or_else(|| home_dir(".claude", &env));
        config.codex_login = codex
            .or_else(|| env(CODEX_LOGIN_ENV))
            .map(PathBuf::from)
            .or_else(|| home_dir(".codex", &env));
        config.antigravity_login = antigravity
            .or_else(|| env(ANTIGRAVITY_LOGIN_ENV))
            .map(PathBuf::from)
            .or_else(|| home_dir(".gemini/antigravity-cli", &env));
        let text = |k: &str| env(k).and_then(|v| v.into_string().ok());
        config.claude_base_url = text(CLAUDE_BASE_URL_ENV);
        config.codex_base_url = text(CODEX_BASE_URL_ENV);
        config.antigravity_base_url = text(ANTIGRAVITY_BASE_URL_ENV);
        if let Some(kind) = sandbox.or_else(|| env(SANDBOX_ENV)) {
            config.sandbox = kind
                .to_str()
                .and_then(SandboxKind::parse)
                .ok_or(format!("--sandbox is {SANDBOX_NAMES}"))?;
        }
        config.sandbox_helper = helper
            .or_else(|| env(SANDBOX_HELPER_ENV))
            .map(PathBuf::from);
        config.orchestrate_helper = orchestrate
            .or_else(|| env(ORCHESTRATE_HELPER_ENV))
            .map(PathBuf::from);
        config.no_keychain = env(NO_KEYCHAIN_ENV).is_some();
        if let Some(pairs) = text(PROXY_RESOLVE_ENV) {
            config.proxy_resolve = resolve(&pairs)?;
        }
        if let Some(ca) = env(PROXY_UPSTREAM_CA_ENV) {
            if config.proxy_resolve.is_empty() {
                return Err(format!(
                    "{PROXY_UPSTREAM_CA_ENV} is taken only with {PROXY_RESOLVE_ENV}"
                ));
            }
            config.proxy_upstream_ca = Some(PathBuf::from(ca));
        }
        if let Some(docker) = env(DOCKER_ENV) {
            config.docker = PathBuf::from(docker);
        }
        if let Some(glab) = env(GLAB_ENV) {
            config.glab = glab.into();
        }
        if let Some(gh) = env(GH_ENV) {
            config.gh = PathBuf::from(gh);
        }
        config.ssh_programs = env(SSH_PROGRAMS_ENV).map(PathBuf::from);
        if let Some(base) = text(GIT_BASE_ENV) {
            config.github_git_base = base;
        }
        config.github_client_id = text(GITHUB_CLIENT_ID_ENV).filter(|id| !id.trim().is_empty());
        if let Some(hold) = hold {
            if config.scripts_dir.is_none() {
                return Err(
                    "--wait-hold-secs needs --scripts-dir: only fake harnesses take another hold"
                        .into(),
                );
            }
            let secs: u64 = hold
                .to_str()
                .and_then(|s| s.parse().ok())
                .ok_or("--wait-hold-secs needs a whole number of seconds")?;
            config.wait_hold = std::time::Duration::from_secs(secs);
        }
        if let Some(check) = check {
            if config.scripts_dir.is_none() {
                return Err("--upgrade-check-ms needs --scripts-dir: it is for tests".into());
            }
            let ms: u64 = check
                .to_str()
                .and_then(|s| s.parse().ok())
                .filter(|ms| *ms > 0)
                .ok_or("--upgrade-check-ms needs a whole number of milliseconds above zero")?;
            config.upgrade_check = std::time::Duration::from_millis(ms);
        }
        config.upgraded_from = upgraded
            .map(|b| {
                b.into_string()
                    .map_err(|_| "--upgraded-from needs a build id")
            })
            .transpose()?;
        if let Some(start) = clock {
            if config.scripts_dir.is_none() {
                return Err(
                    "--fake-clock needs --scripts-dir: only fake harnesses run on it".into(),
                );
            }
            let start: u64 = start
                .to_str()
                .and_then(|s| s.parse().ok())
                .ok_or("--fake-clock needs a time in milliseconds since 1970")?;
            let fake = FakeClock::new(Timestamp::from_millis(start));
            config.clock = Arc::new(fake.clone());
            config.fake_clock = Some(fake);
        }
        Ok(config)
    }
}

fn resolve(pairs: &str) -> Result<std::collections::HashMap<String, x100_vault::Resolved>, String> {
    pairs
        .split(',')
        .filter(|p| !p.trim().is_empty())
        .map(|p| {
            let (host, at) = p
                .split_once('=')
                .ok_or_else(|| format!("{PROXY_RESOLVE_ENV}: {p:?} is not host=address"))?;
            let at = at.trim();
            let resolved = match at.parse::<std::net::SocketAddr>() {
                Ok(socket) => x100_vault::Resolved {
                    ip: socket.ip(),
                    port: Some(socket.port()),
                },
                Err(_) => at
                    .parse::<std::net::IpAddr>()
                    .map(x100_vault::Resolved::from)
                    .map_err(|_| format!("{PROXY_RESOLVE_ENV}: {at:?} is not an address"))?,
            };
            Ok((host.trim().to_ascii_lowercase(), resolved))
        })
        .collect()
}

fn projects_root(home: Option<PathBuf>) -> PathBuf {
    home.unwrap_or_default().join("x100")
}

fn home_dir(name: &str, env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    env("HOME").map(|h| PathBuf::from(h).join(name))
}

pub fn default_data_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))?;
    Some(base.join("x100"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_env(_: &str) -> Option<OsString> {
        None
    }

    #[test]
    fn arguments_beat_the_environment() {
        let env = |k: &str| (k == DATA_DIR_ENV).then(|| OsString::from("/from/env"));
        let c = Config::from_args(["--data-dir".into(), "/from/arg".into()], env).unwrap();
        assert_eq!(c.data_dir, PathBuf::from("/from/arg"));
        let c = Config::from_args([], env).unwrap();
        assert_eq!(c.data_dir, PathBuf::from("/from/env"));
    }

    #[test]
    fn scripts_come_from_an_argument_or_the_environment() {
        let c = Config::from_args(
            [
                "--data-dir".into(),
                "/d".into(),
                "--scripts-dir".into(),
                "/s".into(),
            ],
            no_env,
        )
        .unwrap();
        assert_eq!(c.scripts_dir, Some(PathBuf::from("/s")));
        let env = |k: &str| (k == SCRIPTS_ENV).then(|| OsString::from("/e"));
        let c = Config::from_args(["--data-dir".into(), "/d".into()], env).unwrap();
        assert_eq!(c.scripts_dir, Some(PathBuf::from("/e")));
    }

    #[test]
    fn a_fake_clock_starts_where_it_is_told_and_only_with_fake_harnesses() {
        let args = |extra: &[&str]| -> Vec<OsString> {
            ["--data-dir", "/d"]
                .iter()
                .chain(extra)
                .map(OsString::from)
                .collect()
        };
        let c = Config::from_args(
            args(&["--scripts-dir", "/s", "--fake-clock", "1794387600000"]),
            no_env,
        )
        .unwrap();
        assert_eq!(c.clock.now(), Timestamp::from_millis(1_794_387_600_000));
        assert!(c.fake_clock.is_some());
        assert!(Config::from_args(args(&["--fake-clock", "1794387600000"]), no_env).is_err());
        assert!(
            Config::from_args(
                args(&["--scripts-dir", "/s", "--fake-clock", "soon"]),
                no_env
            )
            .is_err()
        );
        assert!(
            Config::from_args(args(&[]), no_env)
                .unwrap()
                .fake_clock
                .is_none()
        );
    }

    #[test]
    fn each_login_is_the_programs_own_directory_unless_named() {
        let home = |k: &str| (k == "HOME").then(|| OsString::from("/home/b"));
        let c = Config::from_args(["--data-dir".into(), "/d".into()], home).unwrap();
        assert_eq!(c.claude_login, Some(PathBuf::from("/home/b/.claude")));
        assert_eq!(c.codex_login, Some(PathBuf::from("/home/b/.codex")));
        assert_eq!(
            c.antigravity_login,
            Some(PathBuf::from("/home/b/.gemini/antigravity-cli"))
        );
        let named = |k: &str| match k {
            "HOME" => Some(OsString::from("/home/b")),
            CODEX_LOGIN_ENV => Some(OsString::from("/elsewhere/codex")),
            ANTIGRAVITY_LOGIN_ENV => Some(OsString::from("/elsewhere/agy")),
            _ => None,
        };
        let args = ["--data-dir", "/d", "--claude-login", "/throwaway/claude"];
        let c = Config::from_args(args.map(OsString::from), named).unwrap();
        assert_eq!(c.claude_login, Some(PathBuf::from("/throwaway/claude")));
        assert_eq!(c.codex_login, Some(PathBuf::from("/elsewhere/codex")));
        assert_eq!(c.antigravity_login, Some(PathBuf::from("/elsewhere/agy")));
    }

    #[test]
    fn the_projects_root_is_named_or_x100_in_the_home() {
        let home = |k: &str| (k == "HOME").then(|| OsString::from("/home/b"));
        let c = Config::from_args(["--data-dir".into(), "/d".into()], home).unwrap();
        assert_eq!(c.projects_root, PathBuf::from("/home/b/x100"));
        let args = ["--data-dir", "/d", "--projects-root", "/code"];
        let c = Config::from_args(args.map(OsString::from), home).unwrap();
        assert_eq!(c.projects_root, PathBuf::from("/code"));
        let env = |k: &str| (k == PROJECTS_ROOT_ENV).then(|| OsString::from("/env"));
        let c = Config::from_args(["--data-dir".into(), "/d".into()], env).unwrap();
        assert_eq!(c.projects_root, PathBuf::from("/env"));
    }

    #[test]
    fn the_sandbox_and_the_proxys_hosts_are_named_or_the_defaults() {
        let c = Config::from_args(["--data-dir".into(), "/d".into()], no_env).unwrap();
        assert_eq!(c.sandbox, SandboxKind::default_here());
        assert!(c.proxy_resolve.is_empty() && !c.no_keychain);
        let env = |k: &str| match k {
            PROXY_RESOLVE_ENV => Some(OsString::from("A.test=127.0.0.1, b.test=::1")),
            NO_KEYCHAIN_ENV => Some(OsString::from("1")),
            _ => None,
        };
        let args = ["--data-dir", "/d", "--sandbox", "podman"];
        let c = Config::from_args(args.map(OsString::from), env).unwrap();
        assert_eq!(c.sandbox, SandboxKind::Podman);
        assert!(c.no_keychain);
        assert_eq!(c.proxy_resolve.len(), 2);
        assert!(c.proxy_resolve.contains_key("a.test"));
        assert_eq!(c.proxy_resolve["b.test"].port, None);
        let env = |k: &str| match k {
            PROXY_RESOLVE_ENV => Some(OsString::from("a.test=127.0.0.1:8443,b.test=[::1]:9")),
            PROXY_UPSTREAM_CA_ENV => Some(OsString::from("/t/ca.pem")),
            _ => None,
        };
        let c = Config::from_args(["--data-dir".into(), "/d".into()], env).unwrap();
        assert_eq!(c.proxy_resolve["a.test"].port, Some(8443));
        assert_eq!(c.proxy_resolve["b.test"].port, Some(9));
        assert_eq!(c.proxy_upstream_ca, Some(PathBuf::from("/t/ca.pem")));
        let alone = |k: &str| (k == PROXY_UPSTREAM_CA_ENV).then(|| OsString::from("/t/ca.pem"));
        assert!(Config::from_args(["--data-dir".into(), "/d".into()], alone).is_err());
        let args = ["--data-dir", "/d", "--sandbox", "chroot"];
        assert!(Config::from_args(args.map(OsString::from), no_env).is_err());
    }

    #[test]
    fn an_unknown_argument_or_a_missing_value_is_refused() {
        assert!(Config::from_args(["--nope".into()], no_env).is_err());
        assert!(Config::from_args(["--data-dir".into()], no_env).is_err());
    }
}
