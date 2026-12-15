pub(crate) mod rpc;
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

use crate::handle::ConnectionHandle;
use crate::harness::{
    ApiKey, CommandLine, ConnectionSpec, DEFAULT_INHERITED_ENV, Harness, StartError, check_offered,
    url_host,
};
use crate::supervisor::Launch;
use crate::version::VersionPolicy;

pub(crate) const VERSIONS: VersionPolicy = VersionPolicy {
    harness: "Codex",
    minimum: "0.167.0",
    tested: "0.167.1",
};

pub(crate) const TOKEN_VAR: &str = "X100_TOOLS_TOKEN";

#[derive(Debug, Clone)]
pub struct CodexConfig {
    pub program: PathBuf,
    pub base_url: String,
    pub key_env: String,
    pub inherit_env: Vec<String>,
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

fn toml_str(s: &str) -> String {
    serde_json::to_string(s).expect("a string serializes")
}

const FEATURES_OFF: &[&str] = &[
    "apps",
    "plugins",
    "remote_plugin",
    "plugin_discovery_prefetch",
    "plugin_sharing",
    "multi_agent_v2",
    "browser_use",
    "computer_use",
    "tool_suggest",
    "skill_mcp_dependency_install",
    "unbounded_connection_retries",
    "api_key_model_discovery",
    "realtime_conversation",
    "goals",
];

pub(crate) enum Provider<'a> {
    Keyed {
        base_url: &'a str,
        key_env: &'a str,
        retries: u32,
    },
    Login {
        base_url: Option<&'a str>,
        retries: u32,
    },
}

pub(crate) fn config_toml(provider: &Provider, spec: &ConnectionSpec) -> String {
    let mut toml = format!(
        "model = {model}\n\
         model_reasoning_summary = \"detailed\"\n\
         sandbox_mode = \"danger-full-access\"\n\
         check_for_update_on_startup = false\n\
         project_doc_max_bytes = 0\n",
        model = toml_str(&spec.model.0),
    );
    match provider {
        Provider::Keyed { .. } => toml.push_str("model_provider = \"x100\"\n"),
        Provider::Login { .. } => toml.push_str(
            "model_provider = \"x100-login\"\n\
             cli_auth_credentials_store = \"file\"\n",
        ),
    }
    if let Provider::Login {
        base_url: Some(url),
        ..
    } = provider
    {
        toml.push_str(&format!("chatgpt_base_url = {}\n", toml_str(url)));
    }
    let images = matches!(provider, Provider::Login { .. });
    toml.push_str(&format!("\n[features]\nimage_generation = {images}\n"));
    if matches!(
        provider,
        Provider::Login {
            base_url: Some(_),
            ..
        }
    ) {
        toml.push_str("enable_request_compression = false\n");
    }
    for feature in FEATURES_OFF {
        toml.push_str(&format!("{feature} = false\n"));
    }
    toml.push_str("\n[agents]\nenabled = false\n");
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
    toml.push_str(&format!(
        "\n[projects.{dir}]\ntrust_level = \"trusted\"\n",
        dir = toml_str(&spec.dir.display().to_string()),
    ));
    if let Some(tools) = &spec.tools {
        toml.push_str(&format!(
            "\n[mcp_servers.x100]\nurl = {url}\nbearer_token_env_var = \"{TOKEN_VAR}\"\n\
             default_tools_approval_mode = \"approve\"\n\
             tool_timeout_sec = {secs}\n",
            url = toml_str(&tools.url),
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
            holds_calls: true,
        }
    }

    fn api_key(&self) -> Option<ApiKey> {
        Some(ApiKey {
            env: self.config.key_env.clone(),
            host: url_host(&self.config.base_url)?,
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
        let home = connection_dir.join("codex-home");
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

        let line = spec.wrap.connection(CommandLine {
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
    fn every_codex_connection_starts_with_its_telemetry_off() {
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
            let parsed: toml::Table = toml::from_str(&toml).expect("codex config parses as toml");
            for key in [
                "model",
                "model_reasoning_summary",
                "sandbox_mode",
                "check_for_update_on_startup",
                "project_doc_max_bytes",
                "model_provider",
            ] {
                assert!(
                    parsed.contains_key(key),
                    "expected top-level key {key} in\n{toml}"
                );
            }
            let login = matches!(provider, super::Provider::Login { .. });
            assert_eq!(
                parsed["features"]["image_generation"].as_bool(),
                Some(login)
            );
            assert_eq!(parsed["features"]["multi_agent_v2"].as_bool(), Some(false));
            assert_eq!(parsed["agents"]["enabled"].as_bool(), Some(false));
            if login {
                assert!(
                    parsed.contains_key("cli_auth_credentials_store"),
                    "expected top-level cli_auth_credentials_store in\n{toml}"
                );
            }
            assert!(!toml.contains("model_auto_compact_token_limit"), "{toml}");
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
}
