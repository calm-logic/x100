mod rows;
pub(crate) mod stream;
pub(crate) mod terminal;

pub use terminal::{ClaudeTerminal, ClaudeTerminalConfig};

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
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
    harness: "Claude Code",
    minimum: "2.1.0",
    tested: "2.1.322",
};

pub const TOOLS_SERVER: &str = "x100";

const API_HOST: &str = "api.anthropic.com";

pub(crate) const QUIET: &[(&str, &str)] = &[
    ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1"),
    ("DISABLE_TELEMETRY", "1"),
    ("DO_NOT_TRACK", "1"),
    ("DISABLE_ERROR_REPORTING", "1"),
    ("CLAUDE_CODE_DISABLE_FEEDBACK_SURVEY", "1"),
    ("DISABLE_AUTOUPDATER", "1"),
];
pub(crate) const TELEMETRY: &[(&str, &str, &str)] =
    &[("POST", "http-intake.logs.us5.datadoghq.com", "/api/v2/logs")];

pub(crate) const HELD: &[(&str, &str)] = &[
    ("CLAUDE_CODE_MCP_AUTO_BACKGROUND_MS", "0"),
    ("CLAUDE_CODE_DISABLE_MCP_TASK_BACKGROUND", "1"),
];
const CACHE_TTL_ENV: &str = "CLAUDE_CODE_PROMPT_CACHE_TTL";

pub(crate) fn cache_ttl(long: bool) -> (String, String) {
    let ttl = if long { "1h" } else { "5m" };
    (CACHE_TTL_ENV.into(), ttl.into())
}

const COMPACT_WINDOW_ENV: &str = "CLAUDE_CODE_AUTO_COMPACT_WINDOW";

pub(crate) fn compact_window(long: bool) -> (String, String) {
    let window = if long {
        crate::LONG_AUTOCOMPACT_WINDOW
    } else {
        crate::AUTOCOMPACT_WINDOW
    };
    (COMPACT_WINDOW_ENV.into(), window.to_string())
}

const KEY_ENV: &str = "ANTHROPIC_API_KEY";

#[derive(Debug, Clone)]
pub struct ClaudeCodeConfig {
    pub program: PathBuf,
    pub base_url: Option<String>,
    pub inherit_env: Vec<String>,
    pub max_retries: u32,
    pub models: Vec<ModelOffer>,
}

impl Default for ClaudeCodeConfig {
    fn default() -> Self {
        Self::new()
    }
}

impl ClaudeCodeConfig {
    pub fn new() -> Self {
        Self {
            program: PathBuf::from("claude"),
            base_url: None,
            inherit_env: DEFAULT_INHERITED_ENV
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
            max_retries: 1,
            models: models(),
        }
    }
}

const fn micros(n: u64) -> Money {
    Money::from_micros(n)
}

fn rates(input: u64, output: u64, cache_read: u64) -> Rates {
    Rates {
        input: micros(input),
        output: micros(output),
        cache_read: micros(cache_read),
        cache_write_short: micros(input * 5 / 4),
        cache_write_long: micros(input * 2),
    }
}

pub fn context_window(model: &str) -> u64 {
    match model.split('-').find_map(|part| part.parse::<u32>().ok()) {
        Some(major) if major < 5 => 200_000,
        _ => 1_000_000,
    }
}

pub fn models() -> Vec<ModelOffer> {
    let offer = |model: &str, tier: Tier, price: Price| ModelOffer {
        model: ModelName(model.to_owned()),
        tier,
        context_window: context_window(model),
        cache_lifetime: Duration::from_secs(5 * 60),
        levels: Effort::ALL.iter().map(|e| (*e, price)).collect(),
    };
    let flat = |r: Rates| Price {
        rates: r,
        long_context: None,
    };
    vec![
        offer(
            "claude-fable-5-2",
            Tier::Top,
            flat(rates(8_000_000, 40_000_000, 200_000)),
        ),
        offer(
            "claude-opus-5-6",
            Tier::Top,
            flat(rates(4_000_000, 20_000_000, 200_000)),
        ),
        offer(
            "claude-opus-5-5",
            Tier::Top,
            flat(rates(4_000_000, 20_000_000, 200_000)),
        ),
        offer(
            "claude-sonnet-5-6",
            Tier::Mid,
            flat(rates(2_000_000, 10_000_000, 100_000)),
        ),
        offer(
            "claude-sonnet-5-5",
            Tier::Mid,
            flat(rates(2_000_000, 10_000_000, 100_000)),
        ),
        offer(
            "claude-haiku-5-5",
            Tier::Small,
            Price {
                rates: rates(100_000, 500_000, 10_000),
                long_context: Some(LongContext {
                    above: 100_000,
                    rates: rates(500_000, 2_500_000, 50_000),
                }),
            },
        ),
    ]
}

pub(crate) fn effort_flag(effort: Effort) -> &'static str {
    match effort {
        Effort::Low => "low",
        Effort::Medium => "medium",
        Effort::High => "high",
        Effort::Max => "max",
    }
}

pub struct ClaudeCode {
    config: ClaudeCodeConfig,
    clock: Arc<dyn Clock>,
}

impl ClaudeCode {
    pub fn new(config: ClaudeCodeConfig, clock: Arc<dyn Clock>) -> Self {
        Self { config, clock }
    }

    fn environment(&self, config_dir: &Path, long_history: bool) -> Vec<(String, String)> {
        let mut env: Vec<(String, String)> = self
            .config
            .inherit_env
            .iter()
            .filter_map(|k| std::env::var(k).ok().map(|v| (k.clone(), v)))
            .collect();
        let set = [
            ("CLAUDE_CONFIG_DIR", config_dir.display().to_string()),
            (
                "CLAUDE_AUTOCOMPACT_PCT_OVERRIDE",
                crate::AUTOCOMPACT_PCT.to_string(),
            ),
            ("MCP_TOOL_TIMEOUT", crate::MCP_TOOL_TIMEOUT_MS.to_string()),
            (
                "CLAUDE_CODE_MAX_RETRIES",
                self.config.max_retries.to_string(),
            ),
        ];
        env.extend(set.into_iter().map(|(k, v)| (k.to_owned(), v)));
        env.push(compact_window(long_history));
        env.extend(
            QUIET
                .iter()
                .chain(HELD)
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
        );
        if let Some(url) = &self.config.base_url {
            env.push(("ANTHROPIC_BASE_URL".into(), url.clone()));
        }
        env
    }
}

fn write_private(path: &Path, content: &str) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(content.as_bytes())
}

#[async_trait]
impl Harness for ClaudeCode {
    fn kind(&self) -> HarnessKind {
        HarnessKind::ClaudeCode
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

    fn telemetry(&self) -> &'static [(&'static str, &'static str, &'static str)] {
        TELEMETRY
    }

    fn api_key(&self) -> Option<ApiKey> {
        let host = match &self.config.base_url {
            Some(url) => url_host(url)?,
            None => API_HOST.to_owned(),
        };
        Some(ApiKey {
            env: KEY_ENV.into(),
            host,
        })
    }

    async fn start(&self, spec: ConnectionSpec) -> Result<ConnectionHandle, StartError> {
        check_offered(self.kind(), &self.config.models, &spec, self.supports())?;
        let connection_dir = spec.state.clone();
        let (config_dir, persist) = match &spec.session_dir {
            Some(dir) => (dir.clone(), true),
            None => (connection_dir.join("claude-config"), false),
        };
        std::fs::create_dir_all(&config_dir).map_err(StartError::Prepare)?;
        std::fs::create_dir_all(&connection_dir).map_err(StartError::Prepare)?;

        let session_id = spec
            .resume
            .clone()
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());

        let mut args: Vec<String> = [
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--include-partial-messages",
            "--replay-user-messages",
            "--verbose",
            "--bare",
            "--strict-mcp-config",
            "--exclude-dynamic-system-prompt-sections",
            "--model",
            &spec.model.0,
            "--effort",
            effort_flag(spec.effort),
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        if persist {
            if spec.resume.is_some() {
                args.extend(["--resume".to_owned(), session_id.clone()]);
            } else {
                args.extend(["--session-id".to_owned(), session_id.clone()]);
            }
        } else {
            args.push("--no-session-persistence".to_owned());
        }
        if spec.long_cache {
            args.extend([
                "--betas".to_owned(),
                "extended-cache-ttl-2025-04-11".to_owned(),
            ]);
        }
        if let Some(tools) = &spec.tools {
            let mcp = serde_json::json!({
                "mcpServers": { TOOLS_SERVER: {
                    "type": "http",
                    "url": tools.url,
                    "headers": { "Authorization": format!("Bearer {}", tools.token) },
                }}
            });
            let path = connection_dir.join("mcp.json");
            write_private(&path, &mcp.to_string()).map_err(StartError::Prepare)?;
            args.extend([
                "--mcp-config".to_owned(),
                path.display().to_string(),
                "--allowedTools".to_owned(),
                format!("mcp__{TOOLS_SERVER}"),
            ]);
        }
        match spec.permissions {
            Permissions::AskDaemon => {
                args.extend(["--permission-prompt-tool".into(), "stdio".into()])
            }
            Permissions::AllowAll => {
                args.extend(["--permission-mode".into(), "bypassPermissions".into()]);
            }
        }

        let mut env = self.environment(&config_dir, spec.long_history);
        env.push(cache_ttl(spec.long_cache));
        env.extend(spec.env.iter().cloned());

        let line = spec.wrap.connection(CommandLine {
            program: self.config.program.clone(),
            args: args.into_iter().map(Into::into).collect(),
        })?;
        let protocol = stream::ClaudeStream::new(
            spec.system_prompt.clone(),
            spec.initial_context.clone(),
            spec.tools.is_some(),
            persist.then_some(session_id),
            spec.lease,
        )
        .with_model_window(context_window(&spec.model.0));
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
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use x100_core::time::{FakeClock, Timestamp};

    #[test]
    fn every_claude_code_connection_compacts_by_itself_within_a_turn() {
        let clock = Arc::new(FakeClock::new(Timestamp::from_millis(0)));
        let headless = super::ClaudeCode::new(super::ClaudeCodeConfig::new(), clock.clone());
        let terminal = super::ClaudeTerminal::new(super::ClaudeTerminalConfig::new(), clock);
        for (long_history, window) in [(false, "200000"), (true, "300000")] {
            for env in [
                headless.environment(Path::new("/config"), long_history),
                terminal.environment_for_test(Path::new("/home"), long_history),
            ] {
                let get = |k: &str| {
                    env.iter()
                        .rev()
                        .find(|(n, _)| n == k)
                        .map(|(_, v)| v.clone())
                };
                assert_eq!(
                    get("CLAUDE_AUTOCOMPACT_PCT_OVERRIDE").as_deref(),
                    Some("75")
                );
                assert_eq!(
                    get("CLAUDE_CODE_AUTO_COMPACT_WINDOW").as_deref(),
                    Some(window)
                );
                assert_eq!(get("DISABLE_AUTO_COMPACT"), None);
            }
        }
    }

    #[test]
    fn claude_codes_known_telemetry_is_an_exact_endpoint_and_nothing_wider() {
        assert_eq!(
            super::TELEMETRY,
            &[("POST", "http-intake.logs.us5.datadoghq.com", "/api/v2/logs")]
        );
        for (method, host, path) in super::TELEMETRY {
            assert!(!method.is_empty() && path.starts_with('/') && !host.contains('*'));
        }
    }

    #[test]
    fn every_claude_code_connection_starts_with_its_telemetry_off() {
        let clock = Arc::new(FakeClock::new(Timestamp::from_millis(0)));
        let headless = super::ClaudeCode::new(super::ClaudeCodeConfig::new(), clock.clone())
            .environment(Path::new("/config"), false);
        let terminal = super::ClaudeTerminal::new(super::ClaudeTerminalConfig::new(), clock)
            .environment_for_test(Path::new("/home"), false);
        for env in [headless, terminal] {
            for (k, v) in super::QUIET.iter().chain(super::HELD) {
                let last = env.iter().rev().find(|(name, _)| name == k);
                assert_eq!(last.map(|(_, v)| v.as_str()), Some(*v), "{k}");
            }
        }
        let names: Vec<&str> = super::QUIET.iter().map(|(k, _)| *k).collect();
        for k in [
            "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC",
            "DISABLE_TELEMETRY",
            "DO_NOT_TRACK",
            "DISABLE_ERROR_REPORTING",
        ] {
            assert!(names.contains(&k), "{k}");
        }
        assert!(
            super::HELD.contains(&("CLAUDE_CODE_MCP_AUTO_BACKGROUND_MS", "0")),
            "a held call is moved to the background after two minutes"
        );
    }
}
