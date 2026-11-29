//! Codex, run as `codex app-server` on stdio: JSON-RPC 2.0 as JSON lines.
//!
//! Each driver gets a clean environment and its own `CODEX_HOME` holding a `config.toml` x100
//! writes: the provider as a custom one (base URL and key variable), Codex's own sandbox off,
//! approvals as the spec asks, update checks, automatic compaction, AGENTS.md loading and the
//! features that reach other services off, retries set low, and the daemon's tools as an MCP
//! server whose bearer token is read from the environment. Codex reports tokens only, so the cost
//! is computed here from the model's listed price.

mod rpc;
mod terminal;

pub use terminal::{CodexTerminal, CodexTerminalConfig};

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use x100_core::effort::Effort;
use x100_core::harness::{HarnessKind, ModelName, ModelOffer, Support, Tier};
use x100_core::money::{LongContext, Money, Price, Rates};
use x100_core::time::Clock;

use crate::handle::DriverHandle;
use crate::harness::{
    ApiKey, CommandLine, DEFAULT_INHERITED_ENV, DriverSpec, Harness, StartError, check_offered,
    url_host,
};
use crate::supervisor::Launch;
use crate::version::VersionPolicy;

pub(crate) const VERSIONS: VersionPolicy = VersionPolicy {
    harness: "Codex",
    // The app-server v2 methods x100 uses (thread/start, turn/start, thread/compact/start,
    // turn/interrupt) are those of 0.167; nothing older was tried.
    minimum: "0.167.0",
    tested: "0.167.1",
};

/// The variable the daemon's tools token is passed in, named in the MCP configuration.
pub(crate) const TOKEN_VAR: &str = "X100_TOOLS_TOKEN";

#[derive(Debug, Clone)]
pub struct CodexConfig {
    /// The `codex` executable.
    pub program: PathBuf,
    /// The Responses API base URL.
    pub base_url: String,
    /// The environment variable holding the key, set through [`DriverSpec::env`].
    pub key_env: String,
    pub inherit_env: Vec<String>,
    /// Codex's own retries of a failing request and of a broken stream, kept low.
    pub max_retries: u32,
    pub models: Vec<ModelOffer>,
}

impl Default for CodexConfig {
    fn default() -> Self {
        Self::new()
    }
}

impl CodexConfig {
    pub fn new() -> Self {
        Self {
            program: PathBuf::from("codex"),
            base_url: "https://api.openai.com/v1".into(),
            key_env: "OPENAI_API_KEY".into(),
            inherit_env: DEFAULT_INHERITED_ENV
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
            max_retries: 1,
            models: models(),
        }
    }
}

/// Cached input at a tenth of input, cache writes at the input price, and twice everything for a
/// turn whose input passes 272K tokens.
fn price(input: u64, output: u64) -> Price {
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
            above: 272_000,
            rates: rates(input * 2, output * 2),
        }),
    }
}

/// The listed prices of the current Codex models, 2026-11, and each one's tier, read from its
/// price against Claude's: astra at the top, 6.1-sol in the middle at Sonnet's price, 6.1-terra
/// and luna below. The window is what gpt-6-luna reported as `modelContextWindow`; the others were
/// not seen and are assumed to match.
pub fn models() -> Vec<ModelOffer> {
    let offer = |model: &str, tier: Tier, price: Price| ModelOffer {
        model: ModelName(model.to_owned()),
        tier,
        context_window: 258_400,
        cache_lifetime: Duration::from_secs(5 * 60),
        levels: Effort::ALL.iter().map(|e| (*e, price)).collect(),
    };
    vec![
        offer("gpt-6-astra", Tier::Top, price(10_000_000, 50_000_000)),
        offer("gpt-6.1-sol", Tier::Mid, price(2_000_000, 10_000_000)),
        offer("gpt-6.1-terra", Tier::Small, price(1_000_000, 5_000_000)),
        offer("gpt-6-luna", Tier::Small, price(100_000, 500_000)),
    ]
}

pub(crate) fn effort_name(effort: Effort) -> &'static str {
    match effort {
        Effort::Low => "low",
        Effort::Medium => "medium",
        Effort::High => "high",
        Effort::Max => "max",
    }
}

/// A TOML basic string. JSON's string escapes are all valid in TOML.
fn toml_str(s: &str) -> String {
    serde_json::to_string(s).expect("a string serializes")
}

/// Features that reach services other than the provider, or that make Codex start agents and
/// tools of its own.
const FEATURES_OFF: &[&str] = &[
    "apps",
    "plugins",
    "remote_plugin",
    "plugin_discovery_prefetch",
    "plugin_sharing",
    "multi_agent_v2",
    "browser_use",
    "computer_use",
    "image_generation",
    "tool_suggest",
    "skill_mcp_dependency_install",
    "unbounded_connection_retries",
    "api_key_model_discovery",
    "realtime_conversation",
    "goals",
];

/// Which provider a driver's Codex talks to.
pub(crate) enum Provider<'a> {
    /// A provider of x100's own, with the key in an environment variable. Headless drivers.
    Keyed {
        base_url: &'a str,
        key_env: &'a str,
        retries: u32,
    },
    /// OpenAI, on the login in `auth.json`: what a terminal driver runs on. It is a provider of
    /// x100's own that uses the login, since OpenAI's built-in one cannot have its retries set
    /// (Codex refuses to override it). With no base URL Codex picks OpenAI's address by the kind
    /// of login, as for its own provider; a base URL moves it, for tests.
    Login {
        base_url: Option<&'a str>,
        retries: u32,
    },
}

/// The approval policy is set on `thread/start`, not here: 0.167.1 refuses `untrusted` in the file
/// but takes it on the thread.
pub(crate) fn config_toml(provider: &Provider, spec: &DriverSpec) -> String {
    // Keys at the top level come before the first table.
    // Codex's own sandbox is off: its commands run in x100's, which is where the driver runs.
    let mut toml = format!(
        "model = {model}\n\
         sandbox_mode = \"danger-full-access\"\n\
         check_for_update_on_startup = false\n\
         project_doc_max_bytes = 0\n\
         model_auto_compact_token_limit = 1000000000000\n\
         web_search = \"disabled\"\n",
        model = toml_str(&spec.model.0),
    );
    match provider {
        Provider::Keyed { .. } => toml.push_str("model_provider = \"x100\"\n"),
        Provider::Login { .. } => toml.push_str(
            "model_provider = \"x100-login\"\n\
             cli_auth_credentials_store = \"file\"\n",
        ),
    }
    toml.push_str("\n[features]\n");
    for feature in FEATURES_OFF {
        toml.push_str(&format!("{feature} = false\n"));
    }
    // Codex's own sub-agents. Since 0.171 the `multi_agent` feature is deprecated and no longer
    // takes their tools away; this does.
    toml.push_str("\n[agents]\nenabled = false\n");
    // What Codex sends besides the work: its analytics, its feedback uploads and its
    // OpenTelemetry export, all off (0.171 takes `none` for each exporter).
    toml.push_str("\n[analytics]\nenabled = false\n");
    toml.push_str("\n[feedback]\nenabled = false\n");
    toml.push_str(
        "\n[otel]\nexporter = \"none\"\ntrace_exporter = \"none\"\nmetrics_exporter = \"none\"\n",
    );
    if let Provider::Keyed {
        base_url,
        key_env,
        retries,
    } = provider
    {
        toml.push_str(&format!(
            "\n[model_providers.x100]\n\
             name = \"x100\"\n\
             base_url = {base_url}\n\
             env_key = {env_key}\n\
             wire_api = \"responses\"\n\
             request_max_retries = {retries}\n\
             stream_max_retries = {retries}\n",
            base_url = toml_str(base_url),
            env_key = toml_str(key_env),
        ));
    }
    if let Provider::Login { base_url, retries } = provider {
        toml.push_str(
            "\n[model_providers.x100-login]\n\
             name = \"OpenAI\"\n\
             requires_openai_auth = true\n\
             wire_api = \"responses\"\n",
        );
        if let Some(url) = base_url {
            toml.push_str(&format!("base_url = {}\n", toml_str(url)));
        }
        toml.push_str(&format!(
            "request_max_retries = {retries}\nstream_max_retries = {retries}\n"
        ));
    }
    // Trusted ahead, so neither Codex nor its terminal asks, and neither writes the answer down.
    toml.push_str(&format!(
        "\n[projects.{dir}]\ntrust_level = \"trusted\"\n",
        dir = toml_str(&spec.dir.display().to_string()),
    ));
    // The daemon gates its own tools, so Codex never asks about them.
    if let Some(tools) = &spec.tools {
        toml.push_str(&format!(
            "\n[mcp_servers.x100]\nurl = {url}\nbearer_token_env_var = \"{TOKEN_VAR}\"\n\
             default_tools_approval_mode = \"approve\"\n\
             tool_timeout_sec = {secs}\n",
            url = toml_str(&tools.url),
            // Longer than a held `wait`, so Codex never ends the call before the daemon answers.
            secs = crate::MCP_TOOL_TIMEOUT_MS / 1000,
        ));
    }
    toml
}

pub struct Codex {
    config: CodexConfig,
    clock: Arc<dyn Clock>,
}

impl Codex {
    pub fn new(config: CodexConfig, clock: Arc<dyn Clock>) -> Self {
        Self { config, clock }
    }
}

#[async_trait]
impl Harness for Codex {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Codex
    }

    fn models(&self) -> Vec<ModelOffer> {
        self.config.models.clone()
    }

    fn supports(&self) -> Support {
        Support {
            further_turns: true,
            compaction: true,
            context_fill: true,
            permission_hook: true,
            session_resume: true,
            // Measured: with the timeout x100 sets, a call stays open past the hold.
            holds_calls: true,
        }
    }

    /// Asked with a `CODEX_HOME` of its own, empty, as a new driver's is but for its key.
    fn probe_command(
        &self,
        state: &std::path::Path,
        _login: Option<&crate::LoginPlace>,
    ) -> std::io::Result<Option<crate::catalog::ProbeCommand>> {
        let codex_home = state.join("codex-home");
        std::fs::create_dir_all(&codex_home)?;
        let mut env: Vec<(String, String)> = self
            .config
            .inherit_env
            .iter()
            .filter_map(|k| std::env::var(k).ok().map(|v| (k.clone(), v)))
            .collect();
        env.push(("CODEX_HOME".into(), codex_home.display().to_string()));
        crate::catalog::probe_home(&mut env, state)?;
        Ok(Some(crate::catalog::ProbeCommand {
            provider: x100_core::harness::HarnessProvider::Codex,
            program: self.config.program.clone(),
            env,
        }))
    }

    fn api_key(&self) -> Option<ApiKey> {
        Some(ApiKey {
            env: self.config.key_env.clone(),
            host: url_host(&self.config.base_url)?,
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
        let home = driver_dir.join("codex-home");
        std::fs::create_dir_all(&home).map_err(StartError::Prepare)?;
        if let Some(session_dir) = &spec.session_dir {
            let sessions = session_dir.join("sessions");
            std::fs::create_dir_all(&sessions).map_err(StartError::Prepare)?;
            std::os::unix::fs::symlink(&sessions, home.join("sessions"))
                .map_err(StartError::Prepare)?;
        }
        let provider = Provider::Keyed {
            base_url: &self.config.base_url,
            key_env: &self.config.key_env,
            retries: self.config.max_retries,
        };
        std::fs::write(home.join("config.toml"), config_toml(&provider, &spec))
            .map_err(StartError::Prepare)?;

        let mut env: Vec<(String, String)> = self
            .config
            .inherit_env
            .iter()
            .filter_map(|k| std::env::var(k).ok().map(|v| (k.clone(), v)))
            .collect();
        env.push(("CODEX_HOME".into(), home.display().to_string()));
        if let Some(tools) = &spec.tools {
            env.push((TOKEN_VAR.into(), tools.token.clone()));
        }
        env.extend(spec.env.iter().cloned());

        let line = spec.wrap.driver(CommandLine {
            program: self.config.program.clone(),
            args: ["app-server", "--listen", "stdio://"]
                .iter()
                .map(Into::into)
                .collect(),
        })?;
        let protocol = rpc::CodexRpc::new(&spec, price, false);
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
    /// Every Codex driver, on a login or a key, writes a configuration with Codex's analytics,
    /// feedback uploads and OpenTelemetry export off and its update check skipped.
    #[test]
    fn every_codex_driver_starts_with_its_telemetry_off() {
        let spec = crate::harness::test_spec();
        for provider in [
            super::Provider::Login {
                base_url: None,
                retries: 1,
            },
            super::Provider::Keyed {
                base_url: "https://api.openai.com/v1",
                key_env: "OPENAI_API_KEY",
                retries: 1,
            },
        ] {
            let toml = super::config_toml(&provider, &spec);
            for line in [
                "check_for_update_on_startup = false",
                "[analytics]\nenabled = false",
                "[feedback]\nenabled = false",
                "[otel]\nexporter = \"none\"\ntrace_exporter = \"none\"\nmetrics_exporter = \"none\"",
            ] {
                assert!(toml.contains(line), "{line} in\n{toml}");
            }
        }
    }

    /// Codex's own web search runs at the provider, off the machine and past the gate, so every
    /// Codex driver's configuration turns it off at the top level, where Codex reads it (PRD-87).
    #[test]
    fn every_codex_driver_starts_with_hosted_web_search_off() {
        let spec = crate::harness::test_spec();
        for provider in [
            super::Provider::Login {
                base_url: None,
                retries: 1,
            },
            super::Provider::Keyed {
                base_url: "https://api.openai.com/v1",
                key_env: "OPENAI_API_KEY",
                retries: 1,
            },
        ] {
            let toml = super::config_toml(&provider, &spec);
            let parsed: toml::Table = toml.parse().expect("the configuration is TOML");
            assert_eq!(
                parsed.get("web_search").and_then(|v| v.as_str()),
                Some("disabled"),
                "{toml}"
            );
        }
    }
}
