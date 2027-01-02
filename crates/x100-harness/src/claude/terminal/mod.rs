mod children;
#[cfg(test)]
mod code_mode_tests;
mod held;
mod hooks;
#[cfg(test)]
mod order_tests;
pub(crate) mod protocol;
#[cfg(test)]
mod replay_tests;
mod slow_checks;
mod transcript;

use std::net::SocketAddr;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde_json::json;
use x100_core::harness::{HarnessKind, ModelOffer, Support};
use x100_core::run::View;
use x100_core::time::Clock;

use super::{TOOLS_SERVER, effort_flag, models};
use crate::handle::ConnectionHandle;
use crate::harness::{
    ApiKey, CommandLine, ConnectionSpec, DEFAULT_INHERITED_ENV, Harness, LoginPlace, Permissions,
    StartError, check_offered, url_host,
};
use crate::supervisor::{self, Launch};
use crate::terminal::{Size, pty};
use crate::version::VersionPolicy;
use crate::wire::{Wire, remove_dir};

pub(crate) const VERSIONS: VersionPolicy = VersionPolicy {
    harness: "Claude Code",
    minimum: "2.1.295",
    tested: "2.1.353",
};

const HOOKS: &[&str] = &[
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "PermissionRequest",
    "Stop",
    "StopFailure",
    "PostCompact",
    "SessionEnd",
    "SubagentStart",
    "SubagentStop",
];

const LOGIN_FILES: &[&str] = &[".credentials.json"];

const LOGIN_HOSTS: &[&str] = &[
    "api.anthropic.com",
    "console.anthropic.com",
    "platform.claude.com",
    "claude.ai",
];

const TOKEN_ENV: &str = "CLAUDE_CODE_OAUTH_TOKEN";

const CODE_MODE_ENV: (&str, &str) = ("CLAUDE_CODE_EXPERIMENTAL_CODE_MODE", "1");

const CODE_MODE_CONSENT: &[&str] = &[
    "codeModeCaveatsAcceptedV1",
    "codeModeAutoModeCaveatAcceptedV1",
];

const PERMISSION_WAIT_SECS: u64 = 24 * 60 * 60;

#[derive(Debug, Clone)]
pub struct ClaudeTerminalConfig {
    pub program: PathBuf,
    pub base_url: Option<String>,
    pub token: bool,
    pub inherit_env: Vec<String>,
    pub max_retries: u32,
    pub foreground_limit: Duration,
    pub models: Vec<ModelOffer>,
    pub size: Size,
}

const FOREGROUND_LIMIT: Duration = Duration::from_secs(120);

impl Default for ClaudeTerminalConfig {
    fn default() -> Self {
        Self::new()
    }
}

impl ClaudeTerminalConfig {
    pub fn new() -> Self {
        Self {
            program: PathBuf::from("claude"),
            base_url: None,
            token: false,
            inherit_env: DEFAULT_INHERITED_ENV
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
            max_retries: 1,
            foreground_limit: FOREGROUND_LIMIT,
            models: models(),
            size: Size::default(),
        }
    }
}

pub struct ClaudeTerminal {
    config: ClaudeTerminalConfig,
    clock: Arc<dyn Clock>,
}

impl ClaudeTerminal {
    pub fn new(config: ClaudeTerminalConfig, clock: Arc<dyn Clock>) -> Self {
        Self { config, clock }
    }

    fn login_place(&self, spec: &ConnectionSpec) -> Result<LoginPlace, StartError> {
        if !self.config.token {
            return spec.login.clone().ok_or(StartError::NoLogin);
        }
        if !spec.env.iter().any(|(k, _)| k == TOKEN_ENV) {
            return Err(StartError::NoLogin);
        }
        let own = spec
            .session_dir
            .clone()
            .unwrap_or_else(|| spec.state.join("claude-config"));
        std::fs::create_dir_all(&own).map_err(StartError::Prepare)?;
        Ok(LoginPlace::same(own))
    }

    async fn version(
        &self,
        spec: &ConnectionSpec,
        env: &[(String, String)],
    ) -> Result<String, StartError> {
        let line = spec.wrap.connection(CommandLine {
            program: self.config.program.clone(),
            args: vec!["--version".into()],
        })?;
        let run = tokio::process::Command::new(&line.program)
            .args(&line.args)
            .env_clear()
            .envs(env.iter().map(|(k, v)| (k, v)))
            .current_dir(&spec.dir)
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .output();
        let out = tokio::time::timeout(Duration::from_secs(30), run)
            .await
            .map_err(|_| StartError::Refused("`claude --version` did not answer".into()))?
            .map_err(StartError::Spawn)?;
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    }

    fn settings(&self, hooks_at: SocketAddr, secret: &str, status_line: &str) -> serde_json::Value {
        let mut hooks = serde_json::Map::new();
        for event in HOOKS {
            let mut hook = json!({
                "type": "http",
                "url": format!("http://{hooks_at}/hook/{event}"),
                "headers": { hooks::SECRET_HEADER: secret },
            });
            if *event == "PermissionRequest" {
                hook["timeout"] = json!(PERMISSION_WAIT_SECS);
            }
            hooks.insert((*event).to_owned(), json!([{ "hooks": [hook] }]));
        }
        json!({
            "hooks": hooks,
            "statusLine": { "type": "command", "command": status_line },
            "skipDangerousModePermissionPrompt": true,
            "showThinkingSummaries": true,
            "cleanupPeriodDays": 36500,
        })
    }

    #[cfg(test)]
    pub(crate) fn environment_for_test(
        &self,
        home: &Path,
        long_history: bool,
    ) -> Vec<(String, String)> {
        self.environment(home, false, long_history)
    }

    fn environment(
        &self,
        home: &Path,
        code_mode: bool,
        long_history: bool,
    ) -> Vec<(String, String)> {
        let mut env: Vec<(String, String)> = self
            .config
            .inherit_env
            .iter()
            .filter(|k| *k != "HOME" && *k != "TERM")
            .filter_map(|k| std::env::var(k).ok().map(|v| (k.clone(), v)))
            .collect();
        if !env.iter().any(|(k, _)| k == "LANG" || k == "LC_ALL") {
            env.push(("LANG".into(), "C.UTF-8".into()));
        }
        let set = [
            ("HOME", home.display().to_string()),
            ("TERM", "xterm-256color".into()),
            ("COLORTERM", "truecolor".into()),
            (
                "CLAUDE_AUTOCOMPACT_PCT_OVERRIDE",
                crate::AUTOCOMPACT_PCT.to_string(),
            ),
            ("MCP_TOOL_TIMEOUT", crate::MCP_TOOL_TIMEOUT_MS.to_string()),
            ("CLAUDE_CODE_DISABLE_CLAUDE_MDS", "1".into()),
            ("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1".into()),
            ("CLAUDE_CODE_DISABLE_AGENT_VIEW", "1".into()),
            (
                "CLAUDE_CODE_DISABLE_OFFICIAL_MARKETPLACE_AUTOINSTALL",
                "1".into(),
            ),
            (
                "CLAUDE_CODE_MAX_RETRIES",
                self.config.max_retries.to_string(),
            ),
            (
                "CLAUDE_CODE_AUTO_BACKGROUND_TIMEOUT_MS",
                self.config.foreground_limit.as_millis().to_string(),
            ),
        ];
        env.extend(set.into_iter().map(|(k, v)| (k.to_owned(), v)));
        env.push(super::compact_window(long_history));
        env.extend(
            super::QUIET
                .iter()
                .chain(super::HELD)
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
        );
        if code_mode {
            env.push((CODE_MODE_ENV.0.into(), CODE_MODE_ENV.1.into()));
        }
        if let Some(url) = &self.config.base_url {
            env.push(("ANTHROPIC_BASE_URL".into(), url.clone()));
        }
        env
    }
}

const STATUS_LINE: &str = "#!/bin/sh\n\
d=$(dirname \"$0\")\n\
cat > \"$d/status.json.part\" && mv \"$d/status.json.part\" \"$d/status.json\"\n";

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn write_private(path: &Path, content: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(content.as_bytes())
}

const KEYCHAINS: &str = "Library/Keychains";

fn keychains_beside(login: &Path) -> Option<PathBuf> {
    let keychains = login.parent()?.join(KEYCHAINS);
    keychains.is_dir().then_some(keychains)
}

fn make_home(home: &Path, login: &Path, worktree: &Path, code_mode: bool) -> std::io::Result<()> {
    std::fs::create_dir_all(home)?;
    std::os::unix::fs::symlink(login, home.join(".claude"))?;
    if let Some(keychains) = keychains_beside(login) {
        std::fs::create_dir(home.join("Library"))?;
        std::os::unix::fs::symlink(keychains, home.join(KEYCHAINS))?;
    }
    let mut projects = serde_json::Map::new();
    let trusted = json!({ "hasTrustDialogAccepted": true });
    projects.insert(worktree.display().to_string(), trusted.clone());
    if let Ok(real) = worktree.canonicalize() {
        projects.insert(real.display().to_string(), trusted);
    }
    let mut state = json!({
        "hasCompletedOnboarding": true,
        "theme": "dark",
        "projects": projects,
    });
    if code_mode {
        for key in CODE_MODE_CONSENT {
            state[*key] = json!(true);
        }
    }
    write_private(&home.join(".claude.json"), &state.to_string())
}

#[async_trait]
impl Harness for ClaudeTerminal {
    fn kind(&self) -> HarnessKind {
        HarnessKind::ClaudeCodeTerminal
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

    fn view(&self) -> View {
        View::Terminal
    }

    fn login_hosts(&self) -> Vec<String> {
        if self.config.token {
            return Vec::new();
        }
        let mut hosts: Vec<String> = LOGIN_HOSTS.iter().map(|h| (*h).to_owned()).collect();
        hosts.extend(self.config.base_url.as_deref().and_then(url_host));
        hosts
    }

    fn login_files(&self) -> &'static [&'static str] {
        if self.config.token { &[] } else { LOGIN_FILES }
    }

    fn api_key(&self) -> Option<ApiKey> {
        if !self.config.token {
            return None;
        }
        let host = match &self.config.base_url {
            Some(url) => url_host(url)?,
            None => super::API_HOST.to_owned(),
        };
        Some(ApiKey {
            env: TOKEN_ENV.into(),
            host,
        })
    }

    fn telemetry(&self) -> &'static [(&'static str, &'static str, &'static str)] {
        super::TELEMETRY
    }

    async fn start(&self, spec: ConnectionSpec) -> Result<ConnectionHandle, StartError> {
        check_offered(self.kind(), &self.config.models, &spec, self.supports())?;
        let login = self.login_place(&spec)?;
        let offer = self
            .config
            .models
            .iter()
            .find(|m| m.model == spec.model)
            .expect("checked as offered");
        let price = offer
            .levels
            .iter()
            .find(|(e, _)| *e == spec.effort)
            .map(|(_, p)| *p)
            .expect("checked as offered");
        let window = offer.context_window;

        let connection_dir = spec.state.clone();
        let cleanup = Some(connection_dir.clone());
        let prepared = async {
            let home = connection_dir.join("home");
            let own = connection_dir.join("x100");
            std::fs::create_dir_all(&own).map_err(StartError::Prepare)?;
            make_home(&home, &login.inside, &spec.dir, spec.code_mode)
                .map_err(StartError::Prepare)?;
            let mut env = self.environment(&home, spec.code_mode, spec.long_history);
            env.push(super::cache_ttl(spec.long_cache));
            env.extend(spec.env.iter().cloned());
            let reported = self.version(&spec, &env).await?;
            let reported = reported
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .to_owned();
            let warning = VERSIONS.check(&reported).map_err(StartError::Refused)?;
            Ok::<_, StartError>((home, own, env, reported, warning))
        }
        .await;
        let (home, own, env, version, warning) = match prepared {
            Ok(p) => p,
            Err(e) => {
                remove_dir(cleanup.as_ref()).await;
                return Err(e);
            }
        };

        let mut wire = Wire::new();
        let secret = uuid::Uuid::new_v4().to_string();
        let resuming = spec.resume.is_some();
        let session = spec
            .resume
            .clone()
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let (port, server) = match hooks::serve(secret.clone(), wire.tx.clone()).await {
            Ok(s) => s,
            Err(e) => {
                remove_dir(cleanup.as_ref()).await;
                return Err(StartError::Prepare(e));
            }
        };
        wire.tasks.push(server);
        let hooks_at = match spec.expose.expose(([127, 0, 0, 1], port).into()).await {
            Ok(at) => at,
            Err(e) => {
                wire.abandon().await;
                remove_dir(cleanup.as_ref()).await;
                return Err(StartError::Prepare(e));
            }
        };

        let write = |name: &str, content: &str| {
            let path = own.join(name);
            write_private(&path, content).map(|_| path.display().to_string())
        };
        let files = (|| {
            let status_line = own.join("status-line.sh");
            std::fs::write(&status_line, STATUS_LINE)?;
            std::fs::set_permissions(
                &status_line,
                std::os::unix::fs::PermissionsExt::from_mode(0o700),
            )?;
            let status_line = shell_quote(&status_line.display().to_string());
            let settings = write(
                "settings.json",
                &self.settings(hooks_at, &secret, &status_line).to_string(),
            )?;
            let pack = write("start-pack.md", &spec.system_prompt)?;
            let mcp = match &spec.tools {
                Some(tools) => Some(write(
                    "mcp.json",
                    &json!({ "mcpServers": { TOOLS_SERVER: {
                        "type": "http",
                        "url": tools.url,
                        "headers": { "Authorization": format!("Bearer {}", tools.token) },
                    }}})
                    .to_string(),
                )?),
                None => None,
            };
            Ok::<_, std::io::Error>((settings, pack, mcp))
        })();
        let (settings, pack, mcp) = match files {
            Ok(f) => f,
            Err(e) => {
                wire.abandon().await;
                remove_dir(cleanup.as_ref()).await;
                return Err(StartError::Prepare(e));
            }
        };
        let mut args: Vec<String> = vec![
            "--model".into(),
            spec.model.0.clone(),
            "--effort".into(),
            effort_flag(spec.effort).into(),
            "--settings".into(),
            settings,
            "--setting-sources".into(),
            String::new(),
            "--strict-mcp-config".into(),
            "--exclude-dynamic-system-prompt-sections".into(),
            "--disallowedTools".into(),
            "AskUserQuestion".into(),
        ];
        if resuming {
            args.extend(["--resume".into(), session.clone()]);
        } else {
            args.extend([
                "--append-system-prompt-file".into(),
                pack,
                "--session-id".into(),
                session.clone(),
            ]);
        }
        if let Some(mcp) = mcp {
            args.extend([
                "--mcp-config".into(),
                mcp,
                "--allowedTools".into(),
                format!("mcp__{TOOLS_SERVER}"),
            ]);
        }
        args.extend([
            "--permission-mode".into(),
            match spec.permissions {
                Permissions::AllowAll => "bypassPermissions",
                Permissions::AskDaemon => "manual",
            }
            .into(),
        ]);
        let line = spec.wrap.connection(CommandLine {
            program: self.config.program.clone(),
            args: args.into_iter().map(Into::into).collect(),
        })?;
        let (child, terminal) =
            match pty::spawn(&line, &env, &spec.dir, self.config.size, wire.tx.clone()) {
                Ok(spawned) => spawned,
                Err(e) => {
                    wire.abandon().await;
                    remove_dir(cleanup.as_ref()).await;
                    return Err(StartError::Spawn(e));
                }
            };
        spec.on_spawn.call(child.id().unwrap_or_default());
        let screen = terminal.screen();
        wire.terminal = Some(terminal);
        wire.add_child(child);
        let protocol = protocol::ClaudeTerminal::new(
            protocol::Setup {
                lease: spec.lease,
                version,
                warnings: warning.into_iter().collect(),
                session,
                initial_context: spec.initial_context.clone(),
                price,
                window,
                status: own.join("status.json"),
                login: (login, home.join(".claude")),
            },
            screen,
        );
        let launch = Launch {
            support: self.supports(),
            stall: spec.stall,
            permissions: spec.permissions,
            clock: Arc::clone(&self.clock),
            daemon_call: None,
            cleanup,
        };
        supervisor::launch(launch, Box::new(protocol), wire).await
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_home_links_claude_to_the_login_place_and_answers_the_first_run_itself() {
        let base = tempfile::tempdir().unwrap();
        let place = base.path().join("logins/h/login");
        let worktree = base.path().join("work");
        std::fs::create_dir_all(&worktree).unwrap();
        let home = base.path().join("home");
        super::make_home(&home, &place, &worktree, false).unwrap();
        assert_eq!(std::fs::read_link(home.join(".claude")).unwrap(), place);
        let state: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(home.join(".claude.json")).unwrap())
                .unwrap();
        assert_eq!(state["hasCompletedOnboarding"], true);
        assert_eq!(
            state["projects"][worktree.display().to_string()]["hasTrustDialogAccepted"],
            true
        );
        let mut names: Vec<_> = std::fs::read_dir(&home)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        names.sort();
        assert_eq!(names, [".claude", ".claude.json"]);
    }

    #[test]
    fn a_login_beside_a_keychain_is_found_from_the_connections_own_home() {
        let base = tempfile::tempdir().unwrap();
        let login = base.path().join("builder/.claude");
        let keychains = base.path().join("builder/Library/Keychains");
        for dir in [&login, &keychains] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let home = base.path().join("home");
        super::make_home(&home, &login, base.path(), false).unwrap();
        assert_eq!(
            std::fs::read_link(home.join("Library/Keychains")).unwrap(),
            keychains
        );
    }

    #[test]
    fn code_mode_is_asked_for_by_the_variable_and_the_consent_keys_and_off_asks_for_neither() {
        use x100_core::time::{FakeClock, Timestamp};
        let base = tempfile::tempdir().unwrap();
        let worktree = base.path().join("work");
        std::fs::create_dir_all(&worktree).unwrap();
        let harness = super::ClaudeTerminal::new(
            super::ClaudeTerminalConfig::new(),
            std::sync::Arc::new(FakeClock::new(Timestamp::from_millis(0))),
        );
        for on in [true, false] {
            let home = base.path().join(format!("home-{on}"));
            super::make_home(&home, &base.path().join("login"), &worktree, on).unwrap();
            let state: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(home.join(".claude.json")).unwrap())
                    .unwrap();
            for key in super::CODE_MODE_CONSENT {
                assert_eq!(
                    state.get(*key),
                    on.then_some(&serde_json::Value::Bool(true)),
                    "{key}"
                );
            }
            let env = harness.environment(&home, on, false);
            let (name, value) = super::CODE_MODE_ENV;
            let set = env.iter().any(|(k, v)| k == name && v == value);
            assert_eq!(set, on);
            assert_eq!(env.iter().any(|(k, _)| k == name), on);
        }
    }
}
