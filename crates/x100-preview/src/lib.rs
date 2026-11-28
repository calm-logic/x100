#![forbid(unsafe_code)]

//! The Preview tab's page, shown by a helper process inside the app's window.
//!
//! No browser engine renders the app's own interface, so the page is a separate program: the
//! helper (`src/main.rs`) owns one operating-system web view, puts it inside the app's window as a
//! child window, and does what the app tells it. This library is the conversation between them:
//! one JSON object per line, [`Command`]s on the helper's standard input and [`Event`]s on its
//! standard output, and [`Helper`], the app's handle on the running process.
//!
//! The helper quits when its standard input closes, so it never outlives the app.

use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command as Process, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// A rectangle in the app window's device pixels, from its top-left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// What the app tells the helper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Command {
    /// Open this address.
    Load {
        url: String,
    },
    /// Show the page over this part of the app's window.
    Place(Rect),
    /// Stop showing the page; it stays loaded.
    Hide,
    /// Give keyboard focus back to the app's window. A click on the page takes it, and only the
    /// app sees a click anywhere else.
    Blur,
    Back,
    Reload,
}

/// What the helper tells the app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// The page changed: a new address, or it started or finished loading.
    Page(Page),
    /// The builder clicked the page, so it has keyboard focus.
    Focused,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    pub url: String,
    pub can_go_back: bool,
    pub loading: bool,
}

/// How long [`Helper`]'s drop waits for the helper to quit before it kills it.
const QUIT_WAIT: Duration = Duration::from_secs(1);

/// The running helper, as the app holds it. Dropping it stops the helper.
pub struct Helper {
    child: Child,
    stdin: Option<ChildStdin>,
}

impl Helper {
    /// Starts `program` to show pages inside the window `parent` (an X11 window id on Linux, or an
    /// HWND on Windows). Each event it sends is passed to `heard` on a thread of its own, then
    /// `None` once it has ended, however that happened.
    pub fn start(
        program: &Path,
        parent: u64,
        mut heard: impl FnMut(Option<Event>) + Send + 'static,
    ) -> io::Result<Helper> {
        let mut command = Process::new(program);
        command
            .arg("--parent")
            .arg(parent.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // Avoid flashing a console window when embedding the helper inside the desktop app.
            command.creation_flags(0x0800_0000 /* CREATE_NO_WINDOW */);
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
        // Closing its input asks the helper to quit, which lets WebKit end its own processes.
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
            r#"{"event":"page","url":"http://127.0.0.1:5173/","can_go_back":true,"loading":false}"#,
        )
        .unwrap();
        assert_eq!(
            page,
            Event::Page(Page {
                url: "http://127.0.0.1:5173/".into(),
                can_go_back: true,
                loading: false,
            })
        );
    }
}
