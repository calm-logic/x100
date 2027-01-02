use std::ffi::OsString;
use std::fmt;
use std::future::Future;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use x100_core::effort::Effort;
use x100_core::harness::{HarnessKind, ModelName, ModelOffer, Support};
use x100_core::run::Lease;
use x100_core::run::{Failure, View};
use x100_core::settings::DaemonSettings;

use crate::handle::ConnectionHandle;

#[async_trait]
pub trait Harness: Send + Sync {
    fn kind(&self) -> HarnessKind;
    fn models(&self) -> Vec<ModelOffer>;
    fn supports(&self) -> Support;
    fn view(&self) -> View {
        View::Headless
    }
    fn login_hosts(&self) -> Vec<String> {
        Vec::new()
    }
    fn telemetry(&self) -> &'static [(&'static str, &'static str, &'static str)] {
        &[]
    }
    fn login_files(&self) -> &'static [&'static str] {
        &[]
    }
    fn api_key(&self) -> Option<ApiKey> {
        None
    }
    async fn start(&self, spec: ConnectionSpec) -> Result<ConnectionHandle, StartError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginPlace {
    pub inside: PathBuf,
    pub here: PathBuf,
}

impl LoginPlace {
    pub fn same(dir: impl Into<PathBuf>) -> Self {
        let dir = dir.into();
        Self {
            inside: dir.clone(),
            here: dir,
        }
    }

    pub fn here_for(&self, path: &Path, link: &Path) -> PathBuf {
        [link, self.inside.as_path()]
            .iter()
            .find_map(|prefix| path.strip_prefix(prefix).ok())
            .map_or_else(|| path.to_path_buf(), |rest| self.here.join(rest))
    }
}

#[derive(Debug, Clone)]
pub struct ConnectionSpec {
    pub lease: Lease,
    pub model: ModelName,
    pub effort: Effort,
    pub dir: PathBuf,
    pub state: PathBuf,
    pub wrap: CommandWrapper,
    pub expose: Expose,
    pub tmp: Option<PathBuf>,
    pub system_prompt: String,
    pub initial_context: String,
    pub tools: Option<ToolEndpoint>,
    pub env: Vec<(String, String)>,
    pub stall: StallPolicy,
    pub permissions: Permissions,
    pub on_spawn: SpawnHook,
    pub login: Option<LoginPlace>,
    pub resume: Option<String>,
    pub session_dir: Option<PathBuf>,
    pub long_cache: bool,
    pub long_history: bool,
    pub code_mode: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ToolEndpoint {
    pub url: String,
    pub token: String,
}

impl fmt::Debug for ToolEndpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ToolEndpoint")
            .field("url", &self.url)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permissions {
    AllowAll,
    AskDaemon,
}

impl Permissions {
    pub(crate) fn asks(self) -> bool {
        self != Permissions::AllowAll
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StallPolicy {
    pub silent: Duration,
    pub while_tool_runs: Duration,
    pub check_every: Duration,
}

impl StallPolicy {
    pub fn from_settings(settings: &DaemonSettings) -> Self {
        Self {
            silent: settings.stall_timeout,
            while_tool_runs: settings.stall_timeout.saturating_mul(6),
            check_every: Duration::from_secs(1),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandLine {
    pub program: PathBuf,
    pub args: Vec<OsString>,
}

const ENV: &str = "/usr/bin/env";

impl CommandLine {
    pub fn with_vars(self, vars: &[(String, String)]) -> Self {
        if vars.is_empty() {
            return self;
        }
        let mut args: Vec<OsString> = vars
            .iter()
            .map(|(name, value)| format!("{name}={value}").into())
            .collect();
        args.push(self.program.into_os_string());
        args.extend(self.args);
        Self {
            program: ENV.into(),
            args,
        }
    }
}

#[derive(Clone)]
pub struct CommandWrapper(Arc<dyn Fn(CommandLine) -> CommandLine + Send + Sync>);

impl CommandWrapper {
    pub fn identity() -> Self {
        Self(Arc::new(|line| line))
    }

    pub fn new(wrap: impl Fn(CommandLine) -> CommandLine + Send + Sync + 'static) -> Self {
        Self(Arc::new(wrap))
    }

    pub fn apply(&self, line: CommandLine) -> CommandLine {
        (self.0)(line)
    }

    pub fn with_vars(self, vars: Vec<(String, String)>) -> Self {
        Self::new(move |line| self.apply(line.with_vars(&vars)))
    }

    pub(crate) fn connection(&self, line: CommandLine) -> Result<CommandLine, StartError> {
        if line.program.is_absolute() && !line.program.exists() {
            return Err(StartError::Spawn(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("{} is not there", line.program.display()),
            )));
        }
        Ok(self.apply(line))
    }
}

impl Default for CommandWrapper {
    fn default() -> Self {
        Self::identity()
    }
}

impl fmt::Debug for CommandWrapper {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CommandWrapper")
    }
}

type Exposing = Pin<Box<dyn Future<Output = std::io::Result<SocketAddr>> + Send>>;

#[derive(Clone)]
pub struct Expose(Arc<dyn Fn(SocketAddr) -> Exposing + Send + Sync>);

impl Expose {
    pub fn nothing() -> Self {
        Self(Arc::new(|addr| Box::pin(async move { Ok(addr) })))
    }

    pub fn new<F, Fut>(expose: F) -> Self
    where
        F: Fn(SocketAddr) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = std::io::Result<SocketAddr>> + Send + 'static,
    {
        Self(Arc::new(move |addr| Box::pin(expose(addr))))
    }

    pub async fn expose(&self, addr: SocketAddr) -> std::io::Result<SocketAddr> {
        (self.0)(addr).await
    }
}

impl Default for Expose {
    fn default() -> Self {
        Self::nothing()
    }
}

impl fmt::Debug for Expose {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Expose")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiKey {
    pub env: String,
    pub host: String,
}

pub(crate) fn url_host(url: &str) -> Option<String> {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority.rsplit_once('@').map_or(authority, |(_, a)| a);
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next()?,
        None => authority.split(':').next()?,
    };
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

#[derive(Clone)]
pub struct SpawnHook(Arc<dyn Fn(u32) + Send + Sync>);

impl SpawnHook {
    pub fn ignore() -> Self {
        Self(Arc::new(|_| {}))
    }

    pub fn new(hook: impl Fn(u32) + Send + Sync + 'static) -> Self {
        Self(Arc::new(hook))
    }

    pub(crate) fn call(&self, pid: u32) {
        (self.0)(pid)
    }
}

impl fmt::Debug for SpawnHook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SpawnHook")
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("{harness:?} does not offer {model:?} at {effort:?} effort")]
    NotOffered {
        harness: HarnessKind,
        model: ModelName,
        effort: Effort,
    },
    #[error("this harness cannot {0}")]
    Unsupported(&'static str),
    #[error("could not prepare the connection: {0}")]
    Prepare(#[source] std::io::Error),
    #[error("could not start the child process: {0}")]
    Spawn(#[source] std::io::Error),
    #[error("refused: {0}")]
    Refused(String),
    #[error("this harness runs on the builder's own login, and no login directory was given")]
    NoLogin,
    #[error("the connection failed while starting: {failure:?}; its last stderr: {stderr}")]
    Failed { failure: Failure, stderr: String },
}

pub(crate) fn check_offered(
    kind: HarnessKind,
    models: &[ModelOffer],
    spec: &ConnectionSpec,
    support: Support,
) -> Result<(), StartError> {
    let offered = models
        .iter()
        .any(|m| m.model == spec.model && m.levels.iter().any(|(e, _)| *e == spec.effort));
    if !offered {
        return Err(StartError::NotOffered {
            harness: kind,
            model: spec.model.clone(),
            effort: spec.effort,
        });
    }
    if spec.permissions.asks() && !support.permission_hook {
        return Err(StartError::Unsupported("ask the daemon for permission"));
    }
    Ok(())
}

pub const DEFAULT_INHERITED_ENV: &[&str] = &[
    "PATH", "HOME", "USER", "LOGNAME", "SHELL", "LANG", "LC_ALL", "TERM", "TZ", "TMPDIR",
];

#[cfg(test)]
pub(crate) fn test_spec() -> ConnectionSpec {
    ConnectionSpec {
        lease: x100_core::run::Lease::first(x100_core::id::RunId::from_u128(1)),
        model: x100_core::harness::ModelName("m".into()),
        effort: x100_core::effort::Effort::Low,
        dir: "/work".into(),
        state: "/state".into(),
        wrap: CommandWrapper::identity(),
        expose: Expose::nothing(),
        tmp: None,
        system_prompt: String::new(),
        initial_context: String::new(),
        tools: None,
        env: Vec::new(),
        stall: StallPolicy {
            silent: Duration::from_secs(60),
            while_tool_runs: Duration::from_secs(60),
            check_every: Duration::from_secs(60),
        },
        permissions: Permissions::AllowAll,
        on_spawn: SpawnHook::ignore(),
        login: None,
        resume: None,
        session_dir: None,
        long_cache: false,
        long_history: false,
        code_mode: false,
    }
}

#[cfg(test)]
mod tests {
    use super::{CommandLine, CommandWrapper};

    #[test]
    fn variables_are_set_inside_what_wraps_the_program() {
        let asked = CommandLine {
            program: "/bin/agent".into(),
            args: vec!["run".into()],
        };
        let wrap = CommandWrapper::new(|line| CommandLine {
            program: "/bin/box".into(),
            args: [line.program.into()].into_iter().chain(line.args).collect(),
        });
        let vars = vec![("A".to_owned(), "b c".to_owned())];
        let line = wrap.clone().with_vars(vars).apply(asked.clone());
        assert_eq!(line.program, std::path::Path::new("/bin/box"));
        assert_eq!(line.args, ["/usr/bin/env", "A=b c", "/bin/agent", "run"]);
        let without = wrap.clone().with_vars(Vec::new()).apply(asked.clone());
        assert_eq!(without, wrap.apply(asked));
    }

    #[tokio::test]
    async fn exposing_nothing_hands_back_the_address_it_was_given() {
        let at = std::net::SocketAddr::from(([127, 0, 0, 1], 4321));
        assert_eq!(super::Expose::nothing().expose(at).await.unwrap(), at);
    }

    #[test]
    fn a_urls_host_is_found_in_each_form() {
        for (url, host) in [
            ("https://api.example.com/v1", "api.example.com"),
            ("http://Provider.X100.test:8080", "provider.x100.test"),
            ("http://user:pw@host.test/x?y", "host.test"),
            ("http://[::1]:9/v1", "::1"),
            ("api.example.com", "api.example.com"),
        ] {
            assert_eq!(super::url_host(url).as_deref(), Some(host), "{url}");
        }
    }

    #[test]
    fn a_file_named_inside_a_sandbox_is_read_where_it_is_on_this_side() {
        use std::path::Path;
        let login = super::LoginPlace {
            inside: "/sb/logins/h/login".into(),
            here: "/sb/agent/home/logins/h".into(),
        };
        let link = Path::new("/sb/agent/home/d/drv/home/.claude");
        for (named, read) in [
            (
                "/sb/agent/home/d/drv/home/.claude/projects/p/s.jsonl",
                "/sb/agent/home/logins/h/projects/p/s.jsonl",
            ),
            (
                "/sb/logins/h/login/projects/p/s.jsonl",
                "/sb/agent/home/logins/h/projects/p/s.jsonl",
            ),
            ("/elsewhere/s.jsonl", "/elsewhere/s.jsonl"),
        ] {
            assert_eq!(login.here_for(Path::new(named), link), Path::new(read));
        }
        let same = super::LoginPlace::same("/home/b/.claude");
        assert_eq!(
            same.here_for(Path::new("/home/b/.claude/projects/s.jsonl"), link),
            Path::new("/home/b/.claude/projects/s.jsonl")
        );
    }
}
