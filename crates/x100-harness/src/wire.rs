use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nix::sys::signal::Signal;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::Child;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use x100_core::terminal::TermPos;

use crate::handle::ConnectionHandle;
use crate::harness::{CommandLine, SpawnHook, StartError};
use crate::process;
use crate::protocol::{HookCall, Protocol};
use crate::supervisor::{self, Launch};
use crate::terminal::pty::Terminal;
use crate::terminal::{Reported, Size};

const STDERR_LINES: usize = 20;

#[derive(Debug)]
pub(crate) enum Incoming {
    Line(String),
    Closed { broken: bool },
    Exited { code: Option<i32> },
    Output(Vec<u8>),
    Resized(Size),
    Reported(Reported),
    Hook(HookCall),
    TerminalClosed,
    Screen(String, oneshot::Sender<(TermPos, String)>),
}

pub(crate) type Tail = Arc<Mutex<VecDeque<String>>>;

pub(crate) struct Wire {
    pub(crate) children: Vec<Child>,
    pub tx: mpsc::UnboundedSender<Incoming>,
    pub(crate) rx: mpsc::UnboundedReceiver<Incoming>,
    pub lines: Option<mpsc::UnboundedSender<String>>,
    pub closing_lines_stops: bool,
    pub terminal: Option<Terminal>,
    pub stderr: Tail,
    pub tasks: Vec<JoinHandle<()>>,
}

impl Wire {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        Self {
            children: Vec::new(),
            tx,
            rx,
            lines: None,
            closing_lines_stops: false,
            terminal: None,
            stderr: Arc::new(Mutex::new(VecDeque::new())),
            tasks: Vec::new(),
        }
    }

    pub fn add_child(&mut self, child: Child) {
        self.children.push(child);
    }

    pub fn tail(&self, reader: impl AsyncRead + Unpin + Send + 'static) {
        let keep = Arc::clone(&self.stderr);
        tokio::spawn(async move {
            let mut lines = BufReader::new(reader).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let mut tail = keep.lock().expect("stderr tail");
                if tail.len() == STDERR_LINES {
                    tail.pop_front();
                }
                tail.push_back(line);
            }
        });
    }

    pub async fn abandon(mut self) {
        for child in &mut self.children {
            if let Some(pid) = child.id() {
                process::signal_group(pid, Signal::SIGKILL);
            }
            let _ = child.wait().await;
        }
        for task in self.tasks {
            task.abort();
        }
    }
}

pub(crate) async fn launch_piped(
    launch: Launch,
    line: &CommandLine,
    env: &[(String, String)],
    dir: &Path,
    on_spawn: &SpawnHook,
    protocol: Box<dyn Protocol>,
) -> Result<ConnectionHandle, StartError> {
    let mut child = match process::spawn(line, env, dir) {
        Ok(child) => child,
        Err(e) => {
            remove_dir(launch.cleanup.as_ref()).await;
            return Err(StartError::Spawn(e));
        }
    };
    on_spawn.call(child.id().unwrap_or_default());
    let mut wire = Wire::new();
    let stdout = child.stdout.take().expect("stdout is piped");
    let tx = wire.tx.clone();
    tokio::spawn(async move {
        let mut lines = BufReader::new(stdout).lines();
        let broken = loop {
            match lines.next_line().await {
                Ok(Some(line)) => {
                    let _ = tx.send(Incoming::Line(line));
                }
                Ok(None) => break false,
                Err(_) => break true,
            }
        };
        let _ = tx.send(Incoming::Closed { broken });
    });
    wire.lines = Some(spawn_writer(child.stdin.take().expect("stdin is piped")));
    wire.closing_lines_stops = true;
    wire.tail(child.stderr.take().expect("stderr is piped"));
    wire.add_child(child);
    supervisor::launch(launch, protocol, wire).await
}

fn spawn_writer(mut stdin: tokio::process::ChildStdin) -> mpsc::UnboundedSender<String> {
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    tokio::spawn(async move {
        while let Some(mut line) = rx.recv().await {
            line.push('\n');
            if stdin.write_all(line.as_bytes()).await.is_err() || stdin.flush().await.is_err() {
                break;
            }
        }
    });
    tx
}

pub(crate) async fn remove_dir(dir: Option<&PathBuf>) {
    if let Some(dir) = dir {
        let _ = tokio::fs::remove_dir_all(dir).await;
    }
}

pub(crate) async fn wait_for<T>(
    limit: Duration,
    mut ready: impl FnMut() -> Option<T>,
) -> Option<T> {
    let deadline = Instant::now() + limit;
    loop {
        if let Some(value) = ready() {
            return Some(value);
        }
        if Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}
