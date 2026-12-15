#![forbid(unsafe_code)]

mod rules;

use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command as Process, Stdio};
use std::time::{Duration, Instant};

pub use rules::{Answer, Pages, Refusal, Rules};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Command {
    Load { url: String },
    Place(Rect),
    Hide,
    Blur,
    Back,
    Reload,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    Page(Page),
    Focused,
    Open { url: String },
    Refused { what: Refusal },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    pub url: String,
    pub title: String,
    pub can_go_back: bool,
    pub loading: bool,
}

const QUIT_WAIT: Duration = Duration::from_secs(1);

pub struct Helper {
    child: Child,
    stdin: Option<ChildStdin>,
}

impl Helper {
    pub fn start(
        program: &Path,
        parent: u64,
        pages: Pages,
        mut heard: impl FnMut(Option<Event>) + Send + 'static,
    ) -> io::Result<Helper> {
        let mut command = Process::new(program);
        command
            .arg("--parent")
            .arg(parent.to_string())
            .arg("--pages")
            .arg(pages.name())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        let mut child = command.spawn()?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().expect("the helper's stdout is piped");
        std::thread::Builder::new()
            .name("x100-preview events".into())
            .spawn(move || {
                for line in BufReader::new(stdout).lines() {
                    let Ok(line) = line else { break };
                    match serde_json::from_str::<Event>(&line) {
                        Ok(event) => heard(Some(event)),
                        Err(e) => log::warn!("the preview helper said {line:?}: {e}"),
                    }
                }
                heard(None);
            })?;
        Ok(Helper { child, stdin })
    }

    pub fn send(&mut self, command: &Command) -> io::Result<()> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| io::Error::from(io::ErrorKind::BrokenPipe))?;
        let mut line = serde_json::to_string(command).map_err(io::Error::other)?;
        line.push('\n');
        stdin.write_all(line.as_bytes())?;
        stdin.flush()
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        drop(self.stdin.take());
        let until = Instant::now() + QUIT_WAIT;
        while Instant::now() < until {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_and_events_are_one_json_object_each() {
        let place = Command::Place(Rect {
            x: 10,
            y: 20,
            width: 300,
            height: 200,
        });
        assert_eq!(
            serde_json::to_string(&place).unwrap(),
            r#"{"do":"place","x":10,"y":20,"width":300,"height":200}"#
        );
        assert_eq!(
            serde_json::to_string(&Command::Blur).unwrap(),
            r#"{"do":"blur"}"#
        );
        let page: Event = serde_json::from_str(
            r#"{"event":"page","url":"http://127.0.0.1:5173/","title":"Site","can_go_back":true,"loading":false}"#,
        )
        .unwrap();
        assert_eq!(
            page,
            Event::Page(Page {
                url: "http://127.0.0.1:5173/".into(),
                title: "Site".into(),
                can_go_back: true,
                loading: false,
            })
        );
    }
}
