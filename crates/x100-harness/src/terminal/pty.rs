use std::path::Path;
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Child;
use tokio::sync::{mpsc, oneshot};
use x100_core::terminal::TermPos;

use super::{Emulator, PROBE_ANSWER, ReportScanner, Reported, Size};
use crate::harness::CommandLine;
use crate::protocol::Key;
use crate::wire::Incoming;

type Writer = Arc<tokio::sync::Mutex<pty_process::OwnedWritePty>>;

pub(crate) struct Terminal {
    keys: mpsc::UnboundedSender<Vec<Key>>,
    control: mpsc::UnboundedSender<Control>,
    screen: Screen,
}

enum Control {
    Resize(Size),
    Screen(oneshot::Sender<(TermPos, String)>),
}

#[derive(Clone)]
pub(crate) struct Screen(Arc<Mutex<Emulator>>);

impl Screen {
    #[cfg(test)]
    pub fn blank(size: Size) -> Self {
        Self(Arc::new(Mutex::new(Emulator::new(size))))
    }

    #[cfg(test)]
    pub fn showing(size: Size, text: &str) -> Self {
        let mut emulator = Emulator::new(size);
        emulator.feed(text.replace('\n', "\r\n").as_bytes());
        Self(Arc::new(Mutex::new(emulator)))
    }

    pub fn text(&self) -> String {
        self.0.lock().expect("screen").text()
    }
}

impl std::fmt::Debug for Terminal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Terminal")
    }
}

impl Terminal {
    pub fn screen(&self) -> Screen {
        self.screen.clone()
    }

    pub fn type_keys(&self, keys: Vec<Key>) {
        let _ = self.keys.send(keys);
    }

    pub fn resize(&self, size: Size) {
        let _ = self.control.send(Control::Resize(size));
    }

    pub fn screen_now(&self, reply: oneshot::Sender<(TermPos, String)>) {
        let _ = self.control.send(Control::Screen(reply));
    }
}

pub(crate) fn spawn(
    line: &CommandLine,
    env: &[(String, String)],
    dir: &Path,
    size: Size,
    incoming: mpsc::UnboundedSender<Incoming>,
) -> std::io::Result<(Child, Terminal)> {
    let starting = x100_core::starting::lasting();
    let (pty, pts) = pty_process::open().map_err(std::io::Error::other)?;
    pty.resize(pty_size(size)).map_err(std::io::Error::other)?;
    let child = pty_process::Command::new(&line.program)
        .args(&line.args)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)))
        .current_dir(dir)
        .kill_on_drop(true)
        .spawn(pts)
        .map_err(std::io::Error::other)?;
    drop(starting);
    let (read, write) = pty.into_split();
    let writer: Writer = Arc::new(tokio::sync::Mutex::new(write));
    let screen = Screen(Arc::new(Mutex::new(Emulator::new(size))));
    let (keys_tx, keys_rx) = mpsc::unbounded_channel();
    let (control_tx, control_rx) = mpsc::unbounded_channel();
    tokio::spawn(type_keys(Arc::clone(&writer), keys_rx));
    let _ = incoming.send(Incoming::Resized(size));
    tokio::spawn(read_output(
        read,
        writer,
        screen.clone(),
        control_rx,
        incoming,
    ));
    Ok((
        child,
        Terminal {
            keys: keys_tx,
            control: control_tx,
            screen,
        },
    ))
}

fn pty_size(size: Size) -> pty_process::Size {
    pty_process::Size::new(size.rows, size.cols)
}

async fn type_keys(writer: Writer, mut keys: mpsc::UnboundedReceiver<Vec<Key>>) {
    while let Some(batch) = keys.recv().await {
        for key in batch {
            match key {
                Key::Bytes(bytes) => {
                    let mut w = writer.lock().await;
                    if w.write_all(&bytes).await.is_err() || w.flush().await.is_err() {
                        return;
                    }
                }
                Key::Pause(wait) => tokio::time::sleep(wait).await,
            }
        }
    }
}

async fn read_output(
    mut read: pty_process::OwnedReadPty,
    writer: Writer,
    screen: Screen,
    mut control: mpsc::UnboundedReceiver<Control>,
    incoming: mpsc::UnboundedSender<Incoming>,
) {
    let mut scanner = ReportScanner::default();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        tokio::select! {
            read = read.read(&mut buf) => {
                let n = match read {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                let bytes = buf[..n].to_vec();
                let mut answer = Vec::new();
                let mut reports = Vec::new();
                let mut fed = 0;
                {
                    let mut emulator = screen.0.lock().expect("screen");
                    for (end, report) in scanner.scan(&bytes) {
                        answer.extend(emulator.feed(&bytes[fed..end]));
                        fed = end;
                        match report {
                            Reported::Probe => answer.extend_from_slice(PROBE_ANSWER),
                            report => reports.push(report),
                        }
                    }
                    answer.extend(emulator.feed(&bytes[fed..]));
                }
                if !answer.is_empty() {
                    let mut w = writer.lock().await;
                    let _ = w.write_all(&answer).await;
                    let _ = w.flush().await;
                }
                let _ = incoming.send(Incoming::Output(bytes));
                for report in reports {
                    let _ = incoming.send(Incoming::Reported(report));
                }
            }
            Some(request) = control.recv() => match request {
                Control::Resize(size) if size == screen.0.lock().expect("screen").size() => {}
                Control::Resize(size) => {
                    let _ = writer.lock().await.resize(pty_size(size));
                    screen.0.lock().expect("screen").resize(size);
                    let _ = incoming.send(Incoming::Resized(size));
                }
                Control::Screen(reply) => {
                    let text = screen.text();
                    let _ = incoming.send(Incoming::Screen(text, reply));
                }
            },
        }
    }
    let _ = incoming.send(Incoming::TerminalClosed);
}
