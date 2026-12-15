pub(crate) mod acp;
mod segment;
#[cfg(test)]
mod words_tests;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use x100_core::effort::Effort;
use x100_core::harness::{HarnessKind, ModelName, ModelOffer, Support, Tier};
use x100_core::money::{LongContext, Money, Price, Rates};
use x100_core::time::Clock;

use crate::handle::ConnectionHandle;
use crate::harness::{
    ApiKey, CommandLine, ConnectionSpec, DEFAULT_INHERITED_ENV, Harness, Permissions, StartError,
    check_offered, url_host,
};
use crate::supervisor::Launch;
use crate::version::VersionPolicy;

pub(crate) const VERSIONS: VersionPolicy = VersionPolicy {
    harness: "Antigravity",
    minimum: "1.5.0",
    tested: "1.5.26",
};

const API_HOST: &str = "generativelanguage.googleapis.com";
const KEY_ENV: &str = "GEMINI_API_KEY";
const BASE_URL_ENV: &str = "GOOGLE_GEMINI_BASE_URL";
const LOGIN_HOSTS: &[&str] = &[
    "daily-cloudcode-pa.googleapis.com",
    "cloudcode-pa.googleapis.com",
    "aicode.googleapis.com",
    "oauth2.googleapis.com",
    "www.googleapis.com",
    "generativelanguage.googleapis.com",
];
const TELEMETRY: &[(&str, &str, &str)] = &[("POST", "play.googleapis.com", "/log")];
const APP_DATA_DIR: &str = "antigravity-cli";
const OAUTH_TOKEN_FILE: &str = "antigravity-oauth-token";

#[derive(Debug, Clone)]
pub struct AntigravityConfig {
    pub program: PathBuf,
    pub base_url: Option<String>,
    pub key_env: String,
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
    pub program: PathBuf,
    pub base_url: Option<String>,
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

fn prepare_home(
    connection_dir: &Path,
    login: Option<&Path>,
    session_dir: Option<&Path>,
) -> std::io::Result<PathBuf> {
    let home = connection_dir.join("home");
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

    fn telemetry(&self) -> &'static [(&'static str, &'static str, &'static str)] {
        TELEMETRY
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

    async fn start(&self, spec: ConnectionSpec) -> Result<ConnectionHandle, StartError> {
        check_offered(self.kind(), &self.config.models, &spec, self.supports())?;
        let price = self
            .config
            .models
            .iter()
            .find(|m| m.model == spec.model)
            .and_then(|m| m.levels.iter().find(|(e, _)| *e == spec.effort))
            .map(|(_, p)| *p)
            .expect("checked as offered");
        let connection_dir = spec.state.clone();
        let home = prepare_home(&connection_dir, None, spec.session_dir.as_deref())
            .map_err(StartError::Prepare)?;
        let env = build_env(
            &self.config.inherit_env,
            &home,
            self.config.base_url.as_deref(),
            &spec.env,
        );
        let args = build_args(spec.permissions, None);
        let line = spec.wrap.connection(CommandLine {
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
            cleanup: Some(connection_dir),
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

    fn telemetry(&self) -> &'static [(&'static str, &'static str, &'static str)] {
        TELEMETRY
    }

    fn login_hosts(&self) -> Vec<String> {
        let mut hosts: Vec<String> = LOGIN_HOSTS.iter().map(|h| (*h).to_owned()).collect();
        hosts.extend(self.config.base_url.as_deref().and_then(url_host));
        hosts
    }

    fn login_files(&self) -> &'static [&'static str] {
        &[OAUTH_TOKEN_FILE]
    }

    async fn start(&self, spec: ConnectionSpec) -> Result<ConnectionHandle, StartError> {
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
        let connection_dir = spec.state.clone();
        let home = prepare_home(&connection_dir, Some(&login), spec.session_dir.as_deref())
            .map_err(StartError::Prepare)?;
        let env = build_env(
            &self.config.inherit_env,
            &home,
            self.config.base_url.as_deref(),
            &spec.env,
        );
        let args = build_args(spec.permissions, self.config.base_url.as_deref());
        let line = spec.wrap.connection(CommandLine {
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
            cleanup: Some(connection_dir),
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
    #[test]
    fn antigravitys_known_telemetry_is_one_exact_endpoint() {
        assert_eq!(super::TELEMETRY, &[("POST", "play.googleapis.com", "/log")]);
    }

    #[test]
    fn every_antigravity_connection_starts_with_its_telemetry_off() {
        for permissions in [
            crate::harness::Permissions::AllowAll,
            crate::harness::Permissions::AskDaemon,
        ] {
            let args = super::build_args(permissions, None);
            assert!(args.iter().any(|a| a == "--disable-telemetry"), "{args:?}");
        }
    }
}
