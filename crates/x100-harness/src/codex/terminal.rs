use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use futures_util::{SinkExt, StreamExt};
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use x100_core::harness::{HarnessKind, ModelOffer, Support};
use x100_core::run::View;
use x100_core::time::Clock;

use super::{Provider, TOKEN_VAR, config_toml, models, rpc};
use crate::handle::ConnectionHandle;
use crate::harness::{
    CommandLine, ConnectionSpec, DEFAULT_INHERITED_ENV, Harness, StartError, check_offered,
    url_host,
};
use crate::process;
use crate::supervisor::{self, Launch};
use crate::terminal::{Size, pty};
use crate::wire::{Incoming, Wire, remove_dir, wait_for};

const SOCKET_WAIT: Duration = Duration::from_secs(30);

const LOGIN_HOSTS: &[&str] = &[
    "chatgpt.com",
    "ab.chatgpt.com",
    "auth.openai.com",
    "api.openai.com",
];

#[derive(Debug, Clone)]
pub struct CodexTerminalConfig {
    pub program: PathBuf,
    pub base_url: Option<String>,
    pub inherit_env: Vec<String>,
    pub max_retries: u32,
    pub models: Vec<ModelOffer>,
    pub size: Size,
}

impl Default for CodexTerminalConfig {
    fn default() -> Self {
        Self::new()
    }
}

impl CodexTerminalConfig {
    pub fn new() -> Self {
        Self {
            program: PathBuf::from("codex"),
            base_url: None,
            inherit_env: DEFAULT_INHERITED_ENV
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
            max_retries: 1,
            models: models(),
            size: Size::default(),
        }
    }
}

pub struct CodexTerminal {
    config: CodexTerminalConfig,
    clock: Arc<dyn Clock>,
}

impl CodexTerminal {
    pub fn new(config: CodexTerminalConfig, clock: Arc<dyn Clock>) -> Self {
        Self { config, clock }
    }

    fn environment(
        &self,
        home: &Path,
        codex_home: &Path,
        spec: &ConnectionSpec,
    ) -> Vec<(String, String)> {
        let mut env: Vec<(String, String)> = self
            .config
            .inherit_env
            .iter()
            .filter(|k| *k != "HOME" && *k != "TERM")
            .filter_map(|k| std::env::var(k).ok().map(|v| (k.clone(), v)))
            .collect();
        env.push(("HOME".into(), home.display().to_string()));
        env.push(("CODEX_HOME".into(), codex_home.display().to_string()));
        env.push(("TERM".into(), "xterm-256color".into()));
        env.push(("COLORTERM".into(), "truecolor".into()));
        if let Some(tools) = &spec.tools {
            env.push((TOKEN_VAR.into(), tools.token.clone()));
        }
        env.extend(spec.env.iter().cloned());
        env
    }

    fn prepare(&self, spec: &ConnectionSpec, dir: &Path, login: &Path) -> std::io::Result<()> {
        let codex_home = dir.join("codex-home");
        std::fs::create_dir_all(&codex_home)?;
        std::fs::create_dir_all(dir.join("home"))?;
        let socket_dir = dir.join("socket");
        std::fs::create_dir_all(&socket_dir)?;
        std::fs::set_permissions(
            &socket_dir,
            std::os::unix::fs::PermissionsExt::from_mode(0o700),
        )?;
        let provider = Provider::Login {
            base_url: self.config.base_url.as_deref(),
            retries: self.config.max_retries,
        };
        std::fs::write(codex_home.join("config.toml"), config_toml(&provider, spec))?;
        if let Some(session_dir) = &spec.session_dir {
            let sessions = session_dir.join("sessions");
            std::fs::create_dir_all(&sessions)?;
            std::os::unix::fs::symlink(&sessions, codex_home.join("sessions"))?;
        }
        std::os::unix::fs::symlink(login.join("auth.json"), codex_home.join("auth.json"))
    }
}

fn socket_outside(socket: &Path, tmp: Option<&Path>) -> std::io::Result<PathBuf> {
    let target = match std::fs::read_link(socket) {
        Ok(t) if t.is_relative() => socket.parent().unwrap_or(Path::new("/")).join(t),
        Ok(t) => t,
        Err(_) => return Ok(socket.to_path_buf()),
    };
    match (tmp, target.strip_prefix("/tmp")) {
        (Some(tmp), Ok(rest))
            if !rest
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir)) =>
        {
            Ok(tmp.join(rest))
        }
        (Some(_), _) => Err(std::io::Error::other(format!(
            "{} links to {}, outside the sandbox's /tmp",
            socket.display(),
            target.display()
        ))),
        (None, _) => Ok(target),
    }
}

async fn connect_unix(socket: &Path) -> std::io::Result<UnixStream> {
    const SHORT_ENOUGH: usize = 100;
    if socket.as_os_str().len() < SHORT_ENOUGH || !cfg!(target_os = "linux") {
        return UnixStream::connect(socket).await;
    }
    let (Some(dir), Some(name)) = (socket.parent(), socket.file_name()) else {
        return UnixStream::connect(socket).await;
    };
    let dir = std::fs::File::open(dir)?;
    let short = Path::new("/proc/self/fd")
        .join(std::os::fd::AsRawFd::as_raw_fd(&dir).to_string())
        .join(name);
    let stream = UnixStream::connect(&short).await;
    drop(dir);
    stream
}

async fn connect(socket: &Path, wire: &mut Wire) -> std::io::Result<()> {
    let stream = connect_unix(socket).await?;
    let (ws, _) = tokio_tungstenite::client_async("ws://localhost/", stream)
        .await
        .map_err(std::io::Error::other)?;
    let (mut sink, mut frames) = ws.split();
    let (lines_tx, mut lines_rx) = mpsc::unbounded_channel::<String>();
    let tx = wire.tx.clone();
    wire.lines = Some(lines_tx);
    wire.tasks.push(tokio::spawn(async move {
        let broken = loop {
            tokio::select! {
                frame = frames.next() => match frame {
                    Some(Ok(Message::Text(text))) => {
                        let _ = tx.send(Incoming::Line(text.as_str().to_owned()));
                    }
                    Some(Ok(Message::Close(_))) | None => break false,
                    Some(Ok(_)) => {}
                    Some(Err(_)) => break true,
                },
                line = lines_rx.recv() => match line {
                    Some(line) => {
                        if sink.send(Message::text(line)).await.is_err() {
                            break true;
                        }
                    }
                    None => {
                        let _ = sink.close().await;
                        return;
                    }
                },
            }
        };
        let _ = tx.send(Incoming::Closed { broken });
    }));
    Ok(())
}

#[async_trait]
impl Harness for CodexTerminal {
    fn kind(&self) -> HarnessKind {
        HarnessKind::CodexTerminal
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
        let mut hosts: Vec<String> = LOGIN_HOSTS.iter().map(|h| (*h).to_owned()).collect();
        hosts.extend(self.config.base_url.as_deref().and_then(url_host));
        hosts
    }

    fn login_files(&self) -> &'static [&'static str] {
        &["auth.json"]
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
        let dir = spec.state.clone();
        let socket = dir.join("socket").join("app.sock");
        let cleanup = Some(dir.clone());
        if let Err(e) = self.prepare(&spec, &dir, &login) {
            remove_dir(cleanup.as_ref()).await;
            return Err(StartError::Prepare(e));
        }
        let env = self.environment(&dir.join("home"), &dir.join("codex-home"), &spec);
        let address = format!("unix://{}", socket.display());

        let server = spec.wrap.connection(CommandLine {
            program: self.config.program.clone(),
            args: ["app-server", "--listen", &address]
                .iter()
                .map(Into::into)
                .collect(),
        })?;
        let mut child = match process::spawn(&server, &env, &spec.dir) {
            Ok(child) => child,
            Err(e) => {
                remove_dir(cleanup.as_ref()).await;
                return Err(StartError::Spawn(e));
            }
        };
        spec.on_spawn.call(child.id().unwrap_or_default());
        let mut wire = Wire::new();
        wire.tail(child.stdout.take().expect("stdout is piped"));
        wire.tail(child.stderr.take().expect("stderr is piped"));
        let opened = wait_for(SOCKET_WAIT, || {
            let exited = child.try_wait().ok().flatten().is_some();
            (exited || socket.symlink_metadata().is_ok()).then_some(!exited)
        })
        .await;
        wire.add_child(child);
        let connected = match opened {
            Some(true) => match socket_outside(&socket, spec.tmp.as_deref()) {
                Ok(real) => connect(&real, &mut wire).await,
                Err(e) => Err(e),
            },
            _ => Err(std::io::Error::other(format!(
                "codex app-server did not open {}",
                socket.display()
            ))),
        };
        if let Err(e) = connected {
            let stderr = wire
                .stderr
                .lock()
                .expect("tail")
                .iter()
                .cloned()
                .collect::<Vec<_>>();
            wire.abandon().await;
            remove_dir(cleanup.as_ref()).await;
            return Err(StartError::Refused(format!(
                "{e}; its output: {}",
                stderr.join("\n")
            )));
        }
        let tx = wire.tx.clone();
        let protocol = rpc::CodexRpc::new(&spec, price, true);
        let launch = Launch {
            support: self.supports(),
            stall: spec.stall,
            permissions: spec.permissions,
            clock: Arc::clone(&self.clock),
            daemon_call: None,
            cleanup,
        };
        let handle = supervisor::launch(launch, Box::new(protocol), wire).await?;

        let thread = handle.info().session.clone().unwrap_or_default();
        let viewer = spec.wrap.connection(CommandLine {
            program: self.config.program.clone(),
            args: ["--remote", &address, "resume", &thread]
                .iter()
                .map(Into::into)
                .collect(),
        })?;
        match pty::spawn(&viewer, &env, &spec.dir, self.config.size, tx) {
            Ok((child, terminal)) => {
                spec.on_spawn.call(child.id().unwrap_or_default());
                if handle.control().attach(child, terminal).await.is_ok() {
                    return Ok(handle);
                }
                Err(StartError::Refused(
                    "the connection ended before its terminal attached".into(),
                ))
            }
            Err(e) => {
                handle.stop().await;
                Err(StartError::Spawn(e))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_socket_link_out_of_the_sandboxs_tmp_is_refused() {
        let base = tempfile::tempdir().unwrap();
        let tmp = base.path().join("tmp");
        std::fs::create_dir_all(&tmp).unwrap();
        let socket = base.path().join("app.sock");
        for (target, ok) in [
            ("/tmp/codex-daemon-1/s.sock", true),
            ("/var/run/docker.sock", false),
            ("/tmp/../var/run/docker.sock", false),
        ] {
            let _ = std::fs::remove_file(&socket);
            std::os::unix::fs::symlink(target, &socket).unwrap();
            let got = super::socket_outside(&socket, Some(&tmp));
            assert_eq!(got.is_ok(), ok, "{target}: {got:?}");
            if ok {
                assert!(got.unwrap().starts_with(&tmp));
            }
        }
        assert!(super::socket_outside(&socket, None).is_ok());
    }
}
