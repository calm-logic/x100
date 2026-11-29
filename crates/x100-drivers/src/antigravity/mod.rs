//! Antigravity (`agy`), run headless over ACP (JSON-RPC 2.0 on stdio).
//!
//! Two harnesses use the same binary and protocol:
//! - [`Antigravity`] runs on a Gemini API key (`GEMINI_API_KEY`) sent through the vault proxy to
//!   `generativelanguage.googleapis.com`.
//! - [`AntigravityLogin`] runs on the builder's local Google login (`~/.gemini/antigravity-cli`),
//!   symlinking its OAuth token file into each driver's isolated `HOME` without ever reading it. A
//!   sandbox shows that file alone ([`Harness::login_files`]).
//!
//! Each driver gets its own `HOME` under its state directory, so personal customizations under the
//! builder's `~/.gemini` never leak in, and telemetry and built-in customizations are disabled.
//! When a persistent `session_dir` is provided, `conversations` and `brain` are symlinked there so
//! `session/resume` works across driver restarts before the prompt cache expires. Antigravity
//! reports tokens only, so cost is computed here from each model's listed price.

mod acp;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use x100_core::effort::Effort;
use x100_core::harness::{HarnessKind, ModelName, ModelOffer, Support, Tier};
use x100_core::money::{LongContext, Money, Price, Rates};
use x100_core::time::Clock;

use crate::handle::DriverHandle;
use crate::harness::{
    ApiKey, CommandLine, DEFAULT_INHERITED_ENV, DriverSpec, Harness, Permissions, StartError,
    check_offered, url_host,
};
use crate::supervisor::Launch;
use crate::version::VersionPolicy;

pub(crate) const VERSIONS: VersionPolicy = VersionPolicy {
    harness: "Antigravity",
    // ACP stdio mode with `systemPrompt.append`, `session/resume`, and `session/set_config_option`
    // is present in 1.5; nothing older was tried.
    minimum: "1.5.0",
    tested: "1.5.14",
};

/// Google's Gemini API host, where an API key goes unless a base URL names another host.
const API_HOST: &str = "generativelanguage.googleapis.com";
/// The variable `agy` reads a Gemini API key from.
const KEY_ENV: &str = "GEMINI_API_KEY";
/// The variable `agy` reads to override the Gemini API base URL.
const BASE_URL_ENV: &str = "GOOGLE_GEMINI_BASE_URL";
/// Hosts `agy` reaches when running on the builder's Google login.
const LOGIN_HOSTS: &[&str] = &[
    "daily-cloudcode-pa.googleapis.com",
    "cloudcode-pa.googleapis.com",
    "aicode.googleapis.com",
    "oauth2.googleapis.com",
    "www.googleapis.com",
    "generativelanguage.googleapis.com",
];
/// Relative directory under `$HOME/.gemini/` that `agy` uses by default.
const APP_DATA_DIR: &str = "antigravity-cli";
/// The OAuth token file inside the builder's Antigravity login directory. x100 symlinks it and
/// never opens it.
const OAUTH_TOKEN_FILE: &str = "antigravity-oauth-token";

#[derive(Debug, Clone)]
pub struct AntigravityConfig {
    /// The `agy` executable.
    pub program: PathBuf,
    /// Where the Gemini API is reached, if not Google's own API: the fake provider in tests.
    pub base_url: Option<String>,
    /// The environment variable holding the Gemini API key, set through [`DriverSpec::env`].
    pub key_env: String,
    /// Variables taken from the daemon's environment. Keys are never among them.
    pub inherit_env: Vec<String>,
    pub models: Vec<ModelOffer>,
}

impl Default for AntigravityConfig {
    fn default() -> Self {
        Self::new()
    }
}

impl AntigravityConfig {
    pub fn new() -> Self {
        Self {
            program: PathBuf::from("agy"),
            base_url: None,
            key_env: KEY_ENV.into(),
            inherit_env: DEFAULT_INHERITED_ENV
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
            models: models(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct AntigravityLoginConfig {
    /// The `agy` executable.
    pub program: PathBuf,
    /// Where requests go, if not Google's own endpoints: a test server.
    pub base_url: Option<String>,
    /// Variables taken from the daemon's environment. Keys are never among them.
    pub inherit_env: Vec<String>,
    pub models: Vec<ModelOffer>,
}

impl Default for AntigravityLoginConfig {
    fn default() -> Self {
        Self::new()
    }
}

impl AntigravityLoginConfig {
    pub fn new() -> Self {
        Self {
            program: PathBuf::from("agy"),
            base_url: None,
            inherit_env: DEFAULT_INHERITED_ENV
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
            models: login_models(),
        }
    }
}

/// Cached reads at a tenth of input, cache writes at the input price, and twice everything above
/// 200K input tokens for Gemini models.
fn gemini_price(input: u64, output: u64) -> Price {
    let rates = |input: u64, output: u64| Rates {
        input: Money::from_micros(input),
        output: Money::from_micros(output),
        cache_read: Money::from_micros(input / 10),
        cache_write_short: Money::from_micros(input),
        cache_write_long: Money::from_micros(input),
    };
    Price {
        rates: rates(input, output),
        long_context: Some(LongContext {
            above: 200_000,
            rates: rates(input * 2, output * 2),
        }),
    }
}

fn flat_price(input: u64, output: u64, cache_read: u64) -> Price {
    Price {
        rates: Rates {
            input: Money::from_micros(input),
            output: Money::from_micros(output),
            cache_read: Money::from_micros(cache_read),
            cache_write_short: Money::from_micros(input * 5 / 4),
            cache_write_long: Money::from_micros(input * 2),
        },
        long_context: None,
    }
}

/// Gemini models available through `agy` on a Gemini API key.
pub fn models() -> Vec<ModelOffer> {
    let offer = |model: &str, tier: Tier, price: Price| ModelOffer {
        model: ModelName(model.to_owned()),
        tier,
        context_window: 1_048_576,
        cache_lifetime: Duration::from_secs(5 * 60),
        levels: Effort::ALL.iter().map(|e| (*e, price)).collect(),
    };
    vec![
        offer(
            "gemini-4-neon",
            Tier::Top,
            gemini_price(2_000_000, 12_000_000),
        ),
        offer(
            "gemini-4-carbon",
            Tier::Mid,
            gemini_price(1_250_000, 10_000_000),
        ),
        offer(
            "gemini-4-hydrogen",
            Tier::Mid,
            gemini_price(1_250_000, 10_000_000),
        ),
        offer(
            "gemini-3.8-flash",
            Tier::Small,
            gemini_price(300_000, 2_500_000),
        ),
    ]
}

/// Models available through `agy` on the builder's Google login, including hosted Claude models.
pub fn login_models() -> Vec<ModelOffer> {
    let mut out = models();
    let offer = |model: &str, tier: Tier, window: u64, price: Price| ModelOffer {
        model: ModelName(model.to_owned()),
        tier,
        context_window: window,
        cache_lifetime: Duration::from_secs(5 * 60),
        levels: Effort::ALL.iter().map(|e| (*e, price)).collect(),
    };
    out.push(offer(
        "gemini-4-argon",
        Tier::Mid,
        1_048_576,
        gemini_price(1_250_000, 10_000_000),
    ));
    out.push(offer(
        "claude-opus-5-5",
        Tier::Top,
        1_000_000,
        flat_price(4_000_000, 20_000_000, 200_000),
    ));
    out.push(offer(
        "claude-sonnet-5-5",
        Tier::Mid,
        1_000_000,
        flat_price(2_000_000, 10_000_000, 100_000),
    ));
    out
}

fn support() -> Support {
    Support {
        further_turns: true,
        compaction: true,
        context_fill: true,
        permission_hook: true,
        session_resume: true,
        holds_calls: false,
    }
}

/// Creates an isolated `HOME` for one `agy` process, symlinking persistent session storage and,
/// for login drivers, the builder's OAuth token file without opening it.
fn prepare_home(
    driver_dir: &Path,
    login: Option<&Path>,
    session_dir: Option<&Path>,
) -> std::io::Result<PathBuf> {
    let home = driver_dir.join("home");
    let app_data = home.join(".gemini").join(APP_DATA_DIR);
    std::fs::create_dir_all(&app_data)?;
    if let Some(session_dir) = session_dir {
        for sub in ["conversations", "brain"] {
            let target = session_dir.join(sub);
            std::fs::create_dir_all(&target)?;
            std::os::unix::fs::symlink(&target, app_data.join(sub))?;
        }
    }
    if let Some(login) = login {
        std::os::unix::fs::symlink(
            login.join(OAUTH_TOKEN_FILE),
            app_data.join(OAUTH_TOKEN_FILE),
        )?;
    }
    Ok(home)
}

/// `agy models` asked in a home under `state` laid out as a driver's, on `login` if given.
fn probe_command(
    program: &Path,
    inherit: &[String],
    base_url: Option<&str>,
    state: &Path,
    login: Option<&Path>,
) -> std::io::Result<Option<crate::catalog::ProbeCommand>> {
    let home = prepare_home(state, login, None)?;
    let mut env = build_env(inherit, &home, base_url, &[]);
    crate::catalog::probe_home(&mut env, state)?;
    Ok(Some(crate::catalog::ProbeCommand {
        provider: x100_core::harness::HarnessProvider::Antigravity,
        program: program.to_path_buf(),
        env,
    }))
}

fn build_env(
    inherit: &[String],
    home: &Path,
    base_url: Option<&str>,
    spec_env: &[(String, String)],
) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = inherit
        .iter()
        .filter(|k| {
            !matches!(
                k.as_str(),
                "HOME" | "GEMINI_API_KEY" | "GOOGLE_API_KEY" | "GOOGLE_GEMINI_BASE_URL"
            )
        })
        .filter_map(|k| std::env::var(k).ok().map(|v| (k.clone(), v)))
        .collect();
    if let Some(url) = base_url {
        env.push((BASE_URL_ENV.into(), url.to_owned()));
    }
    // Keep the driver's isolated HOME even if the caller passed a HOME in spec.env.
    env.extend(spec_env.iter().filter(|(k, _)| k != "HOME").cloned());
    env.push(("HOME".into(), home.display().to_string()));
    env
}

fn build_args(permissions: Permissions, cloud_code_endpoint: Option<&str>) -> Vec<String> {
    let mut args = vec![
        "acp".to_owned(),
        "--stdio".to_owned(),
        "--disable-telemetry".to_owned(),
        "--include-default-customizations=false".to_owned(),
    ];
    if permissions == Permissions::AllowAll {
        args.push("--dangerously-skip-permissions".to_owned());
    }
    if let Some(endpoint) = cloud_code_endpoint {
        args.push(format!("--cloud_code_endpoint={endpoint}"));
    }
    args
}

/// Antigravity run headless as `agy acp` on a Gemini API key.
pub struct Antigravity {
    config: AntigravityConfig,
    clock: Arc<dyn Clock>,
}

impl Antigravity {
    pub fn new(config: AntigravityConfig, clock: Arc<dyn Clock>) -> Self {
        Self { config, clock }
    }
}

#[async_trait]
impl Harness for Antigravity {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Antigravity
    }

    fn models(&self) -> Vec<ModelOffer> {
        self.config.models.clone()
    }

    fn supports(&self) -> Support {
        support()
    }

    /// Asked in a home of its own with no login, as a new driver's but for its key.
    fn probe_command(
        &self,
        state: &Path,
        _login: Option<&crate::LoginPlace>,
    ) -> std::io::Result<Option<crate::catalog::ProbeCommand>> {
        probe_command(
            &self.config.program,
            &self.config.inherit_env,
            self.config.base_url.as_deref(),
            state,
            None,
        )
    }

    fn api_key(&self) -> Option<ApiKey> {
        let host = match &self.config.base_url {
            Some(url) => url_host(url)?,
            None => API_HOST.to_owned(),
        };
        Some(ApiKey {
            env: self.config.key_env.clone(),
            host,
        })
    }

    async fn start(&self, spec: DriverSpec) -> Result<DriverHandle, StartError> {
        check_offered(self.kind(), &self.config.models, &spec, self.supports())?;
        let price = self
            .config
            .models
            .iter()
            .find(|m| m.model == spec.model)
            .and_then(|m| m.levels.iter().find(|(e, _)| *e == spec.effort))
            .map(|(_, p)| *p)
            .expect("checked as offered");
        let driver_dir = spec.state.clone();
        let home = prepare_home(&driver_dir, None, spec.session_dir.as_deref())
            .map_err(StartError::Prepare)?;
        let env = build_env(
            &self.config.inherit_env,
            &home,
            self.config.base_url.as_deref(),
            &spec.env,
        );
        let args = build_args(spec.permissions, None);
        let line = spec.wrap.driver(CommandLine {
            program: self.config.program.clone(),
            args: args.into_iter().map(Into::into).collect(),
        })?;
        let protocol = acp::AntigravityAcp::new(&spec, price, true);
        let launch = Launch {
            support: self.supports(),
            stall: spec.stall,
            permissions: spec.permissions,
            clock: Arc::clone(&self.clock),
            daemon_call: None,
            cleanup: Some(driver_dir),
        };
        crate::wire::launch_piped(
            launch,
            &line,
            &env,
            &spec.dir,
            &spec.on_spawn,
            Box::new(protocol),
        )
        .await
    }
}

/// Antigravity run headless as `agy acp` on the builder's local Google login.
pub struct AntigravityLogin {
    config: AntigravityLoginConfig,
    clock: Arc<dyn Clock>,
}

impl AntigravityLogin {
    pub fn new(config: AntigravityLoginConfig, clock: Arc<dyn Clock>) -> Self {
        Self { config, clock }
    }
}

#[async_trait]
impl Harness for AntigravityLogin {
    fn kind(&self) -> HarnessKind {
        HarnessKind::AntigravityLogin
    }

    fn models(&self) -> Vec<ModelOffer> {
        self.config.models.clone()
    }

    fn supports(&self) -> Support {
        support()
    }

    fn login_hosts(&self) -> Vec<String> {
        let mut hosts: Vec<String> = LOGIN_HOSTS.iter().map(|h| (*h).to_owned()).collect();
        hosts.extend(self.config.base_url.as_deref().and_then(url_host));
        hosts
    }

    /// Asked in a home laid out as a driver's, whose token file is the login's.
    fn probe_command(
        &self,
        state: &Path,
        login: Option<&crate::LoginPlace>,
    ) -> std::io::Result<Option<crate::catalog::ProbeCommand>> {
        let Some(login) = login else {
            return Ok(None);
        };
        probe_command(
            &self.config.program,
            &self.config.inherit_env,
            self.config.base_url.as_deref(),
            state,
            Some(&login.inside),
        )
    }

    /// Only the token file, bound alone: a program that renames over it on a refresh gets
    /// `EBUSY`, and the driver says so (see `failure::login_not_saved`).
    fn login_files(&self) -> &'static [&'static str] {
        &[OAUTH_TOKEN_FILE]
    }

    async fn start(&self, spec: DriverSpec) -> Result<DriverHandle, StartError> {
        check_offered(self.kind(), &self.config.models, &spec, self.supports())?;
        let login = spec.login.clone().ok_or(StartError::NoLogin)?.inside;
        let price = self
            .config
            .models
            .iter()
            .find(|m| m.model == spec.model)
            .and_then(|m| m.levels.iter().find(|(e, _)| *e == spec.effort))
            .map(|(_, p)| *p)
            .expect("checked as offered");
        let driver_dir = spec.state.clone();
        let home = prepare_home(&driver_dir, Some(&login), spec.session_dir.as_deref())
            .map_err(StartError::Prepare)?;
        let env = build_env(
            &self.config.inherit_env,
            &home,
            self.config.base_url.as_deref(),
            &spec.env,
        );
        let args = build_args(spec.permissions, self.config.base_url.as_deref());
        let line = spec.wrap.driver(CommandLine {
            program: self.config.program.clone(),
            args: args.into_iter().map(Into::into).collect(),
        })?;
        let protocol = acp::AntigravityAcp::new(&spec, price, false);
        let launch = Launch {
            support: self.supports(),
            stall: spec.stall,
            permissions: spec.permissions,
            clock: Arc::clone(&self.clock),
            daemon_call: None,
            cleanup: Some(driver_dir),
        };
        crate::wire::launch_piped(
            launch,
            &line,
            &env,
            &spec.dir,
            &spec.on_spawn,
            Box::new(protocol),
        )
        .await
    }
}

#[cfg(test)]
mod quiet_tests {
    /// Every Antigravity driver starts `agy` with its telemetry off, its one switch for it.
    #[test]
    fn every_antigravity_driver_starts_with_its_telemetry_off() {
        for permissions in [
            crate::harness::Permissions::AllowAll,
            crate::harness::Permissions::AskDaemon,
        ] {
            let args = super::build_args(permissions, None);
            assert!(args.iter().any(|a| a == "--disable-telemetry"), "{args:?}");
        }
    }
}
