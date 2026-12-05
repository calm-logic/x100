//! Claude Code, run headless on stream-json in both directions.
//!
//! Each driver gets a clean environment, its own `CLAUDE_CONFIG_DIR`, `--bare` (no hooks, plugins,
//! CLAUDE.md discovery or keychain), automatic updates and compaction off, retries set low, and an
//! MCP configuration for this run alone that points at the daemon's tools. The start pack is
//! appended to the system prompt through the `initialize` control request, so its size is not
//! limited by the command line.

mod rows;
mod stream;
mod terminal;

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

use crate::handle::DriverHandle;
use crate::harness::{
    ApiKey, CommandLine, DEFAULT_INHERITED_ENV, DriverSpec, Harness, Permissions, StartError,
    check_offered, url_host,
};
use crate::supervisor::Launch;
use crate::version::VersionPolicy;

pub(crate) const VERSIONS: VersionPolicy = VersionPolicy {
    harness: "Claude Code",
    // `--bare`, `--effort`, stream-json input and the permission prompt tool are all present
    // in 2.1; nothing older was tried.
    minimum: "2.1.0",
    tested: "2.1.322",
};

/// The MCP server name x100's tools appear under, so the model sees `mcp__x100__<tool>`.
pub const TOOLS_SERVER: &str = "x100";

/// Anthropic's API, where a key goes unless a base URL names another host.
const API_HOST: &str = "api.anthropic.com";

/// Claude Code's own switches for what it sends besides the work: every driver, in a terminal or
/// headless, starts with all of them on. Claude Code 2.1.332 checks the first three for its
/// telemetry and feature flags (`essential-traffic` and `no-telemetry` in its code), the next for
/// error reports, and the last for its feedback survey; the updater is off as well. The proxy
/// still holds any host no rule covers, so whatever sends anyway is seen, not let through.
pub(crate) const QUIET: &[(&str, &str)] = &[
    ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1"),
    ("DISABLE_TELEMETRY", "1"),
    ("DO_NOT_TRACK", "1"),
    ("DISABLE_ERROR_REPORTING", "1"),
    ("CLAUDE_CODE_DISABLE_FEEDBACK_SURVEY", "1"),
    ("DISABLE_AUTOUPDATER", "1"),
];
/// What Claude Code is known to send as telemetry whatever its switches say: the log intake it
/// was seen to post to when run by hand in a sandbox without them (`docs/HARNESSES.md`). The
/// endpoint only; the host serves Datadog's log intake for anyone's key, so no other path on it
/// and no other site's host is listed.
pub(crate) const TELEMETRY: &[(&str, &str, &str)] =
    &[("POST", "http-intake.logs.us5.datadoghq.com", "/api/v2/logs")];

/// What keeps a call to one of x100's tools in the turn for as long as the daemon holds it. Claude
/// Code 2.1.332 moves a call to an MCP tool still open after about two minutes (measured: 114 s)
/// into the background, tells the model to keep working, and later brings the answer in as a
/// notification outside the turn x100 gave. A held `wait` then stops holding the turn (a chief
/// went on to report with its lead's work still open, tsk_01M8JJVSTY92NFNZE6SKAFR9BD). The first
/// switch turns that timer off; the second, read in its code and not measured, turns off moving a
/// call aside when a message arrives while it runs.
pub(crate) const HELD: &[(&str, &str)] = &[
    ("CLAUDE_CODE_MCP_AUTO_BACKGROUND_MS", "0"),
    ("CLAUDE_CODE_DISABLE_MCP_TASK_BACKGROUND", "1"),
];
/// The variable Claude Code reads an API key from.
const KEY_ENV: &str = "ANTHROPIC_API_KEY";

#[derive(Debug, Clone)]
pub struct ClaudeCodeConfig {
    /// The `claude` executable.
    pub program: PathBuf,
    /// Where the provider is reached, if not Anthropic's own API: the fake provider in tests.
    pub base_url: Option<String>,
    /// Variables taken from the daemon's environment. Keys are never among them.
    pub inherit_env: Vec<String>,
    /// Claude Code's own retries of a failing request, kept low so the router moves work on.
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

/// Input, output and cache read per million tokens; cache writes are 1.25 times input for five
/// minutes and twice input for an hour.
fn rates(input: u64, output: u64, cache_read: u64) -> Rates {
    Rates {
        input: micros(input),
        output: micros(output),
        cache_read: micros(cache_read),
        cache_write_short: micros(input * 5 / 4),
        cache_write_long: micros(input * 2),
    }
}

/// The context window Claude Code gives a Claude model, in tokens. The 5 models and later run at
/// a million; the 4 models and earlier at 200,000, and Claude Code refuses a longer prompt for them
/// as too long, so a pack sized for a million would never start.
pub fn context_window(model: &str) -> u64 {
    match model.split('-').find_map(|part| part.parse::<u32>().ok()) {
        Some(major) if major < 5 => 200_000,
        _ => 1_000_000,
    }
}

/// The listed prices of the current Claude models, 2026-11, and each one's tier: Fable and Opus at
/// the top, Sonnet in the middle, Haiku below. Claude Code reports its own cost, so the prices
/// serve the router's choice, not the ledger.
pub fn models() -> Vec<ModelOffer> {
    let offer = |model: &str, tier: Tier, price: Price| ModelOffer {
        model: ModelName(model.to_owned()),
        tier,
        context_window: context_window(model),
        // Claude Code writes the five-minute cache.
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
            "claude-opus-5-5",
            Tier::Top,
            flat(rates(4_000_000, 20_000_000, 200_000)),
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

    /// The driver's environment before the project's own variables, which come last.
    fn environment(&self, config_dir: &Path) -> Vec<(String, String)> {
        let mut env: Vec<(String, String)> = self
            .config
            .inherit_env
            .iter()
            .filter_map(|k| std::env::var(k).ok().map(|v| (k.clone(), v)))
            .collect();
        let set = [
            ("CLAUDE_CONFIG_DIR", config_dir.display().to_string()),
            // x100 compacts between turns, past `retire_at_context`; this is the backstop for a
            // single turn that grows past the window, which would otherwise fail on "Prompt is
            // too long" with nothing left to compact it.
            (
                "CLAUDE_AUTOCOMPACT_PCT_OVERRIDE",
                crate::AUTOCOMPACT_PCT.to_string(),
            ),
            // Claude Code ends a call to an MCP tool after 60 s without this, which a held `wait`
            // outlasts; measured on 2.1.332.
            ("MCP_TOOL_TIMEOUT", crate::MCP_TOOL_TIMEOUT_MS.to_string()),
            (
                "CLAUDE_CODE_MAX_RETRIES",
                self.config.max_retries.to_string(),
            ),
        ];
        env.extend(set.into_iter().map(|(k, v)| (k.to_owned(), v)));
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
            // Measured: with the timeout x100 sets, a call stays open past the hold.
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

    async fn start(&self, spec: DriverSpec) -> Result<DriverHandle, StartError> {
        check_offered(self.kind(), &self.config.models, &spec, self.supports())?;
        let driver_dir = spec.state.clone();
        // When a persistent session directory is provided, keep Claude's session files there so
        // a later driver can `--resume` the conversation before the prompt cache expires.
        let (config_dir, persist) = match &spec.session_dir {
            Some(dir) => (dir.clone(), true),
            None => (driver_dir.join("claude-config"), false),
        };
        std::fs::create_dir_all(&config_dir).map_err(StartError::Prepare)?;
        std::fs::create_dir_all(&driver_dir).map_err(StartError::Prepare)?;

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
            // A file only this user can read, so the token is not on the command line.
            let path = driver_dir.join("mcp.json");
            write_private(&path, &mcp.to_string()).map_err(StartError::Prepare)?;
            args.extend([
                "--mcp-config".to_owned(),
                path.display().to_string(),
                // The daemon gates its own tools, so the harness never asks about them.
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

        let mut env = self.environment(&config_dir);
        env.extend(spec.env.iter().cloned());

        let line = spec.wrap.driver(CommandLine {
            program: self.config.program.clone(),
            args: args.into_iter().map(Into::into).collect(),
        })?;
        let protocol = stream::ClaudeStream::new(
            spec.start_pack.clone(),
            spec.initial_context.clone(),
            spec.tools.is_some(),
            persist.then_some(session_id),
        );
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
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use x100_core::time::{FakeClock, Timestamp};

    /// Every Claude Code driver compacts by itself within a turn at 75% of its window, the backstop
    /// to x100's compaction between turns: with auto-compaction off, one long turn on a 200k-token
    /// model failed on "Prompt is too long".
    #[test]
    fn every_claude_code_driver_compacts_by_itself_within_a_turn() {
        let clock = Arc::new(FakeClock::new(Timestamp::from_millis(0)));
        let headless = super::ClaudeCode::new(super::ClaudeCodeConfig::new(), clock.clone())
            .environment(Path::new("/config"));
        let terminal = super::ClaudeTerminal::new(super::ClaudeTerminalConfig::new(), clock)
            .environment_for_test(Path::new("/home"));
        for env in [headless, terminal] {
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
            assert_eq!(get("DISABLE_AUTO_COMPACT"), None);
        }
    }

    /// What is dropped is exact endpoints, never a host, and only what has been seen sent.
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

    /// Every Claude Code driver, headless or in a terminal, starts with all of Claude Code's own
    /// switches for its telemetry, error reports, feature flags, survey and updater on.
    #[test]
    fn every_claude_code_driver_starts_with_its_telemetry_off() {
        let clock = Arc::new(FakeClock::new(Timestamp::from_millis(0)));
        let headless = super::ClaudeCode::new(super::ClaudeCodeConfig::new(), clock.clone())
            .environment(Path::new("/config"));
        let terminal = super::ClaudeTerminal::new(super::ClaudeTerminalConfig::new(), clock)
            .environment_for_test(Path::new("/home"));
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
