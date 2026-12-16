mod common;

use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::*;
use portable_pty::{CommandBuilder, PtySize, native_pty_system};

const ROWS: u16 = 40;
const COLS: u16 = 130;

struct Pty {
    child: Box<dyn portable_pty::Child + Send + Sync>,
    writer: Box<dyn Write + Send>,
    screen: Arc<Mutex<vt100::Parser>>,
    _master: Box<dyn portable_pty::MasterPty + Send>,
}

impl Pty {
    fn spawn(run: &Run) -> Pty {
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: ROWS,
                cols: COLS,
                pixel_width: 0,
                pixel_height: 0,
            })
            .expect("a pseudo-terminal");
        let mut cmd = CommandBuilder::new(env!("CARGO_BIN_EXE_x100"));
        cmd.arg("--socket");
        cmd.arg(run.daemon.socket());
        cmd.env("TERM", "xterm-256color");
        let child = pair.slave.spawn_command(cmd).expect("x100 starts");
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().expect("a reader");
        let writer = pair.master.take_writer().expect("a writer");
        let screen = Arc::new(Mutex::new(vt100::Parser::new(ROWS, COLS, 0)));
        let fed = Arc::clone(&screen);
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    return;
                }
                fed.lock().unwrap().process(&buf[..n]);
            }
        });
        Pty {
            child,
            writer,
            screen,
            _master: pair.master,
        }
    }

    fn text(&self) -> String {
        self.screen.lock().unwrap().screen().contents()
    }

    fn send(&mut self, bytes: &str) {
        self.writer
            .write_all(bytes.as_bytes())
            .expect("keys are written");
        self.writer.flush().unwrap();
    }

    fn wait_for(&self, what: &str, mut done: impl FnMut(&str) -> bool) -> String {
        let until = Instant::now() + WAIT;
        loop {
            let text = self.text();
            if done(&text) {
                return text;
            }
            assert!(
                Instant::now() < until,
                "timed out waiting until {what}; the screen shows\n{text}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn quit(&mut self) -> portable_pty::ExitStatus {
        self.send("\x03");
        let until = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(status) = self.child.try_wait().expect("waits") {
                return status;
            }
            assert!(
                Instant::now() < until,
                "x100 did not quit; the screen shows\n{}",
                self.text()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

fn open_row(x: &mut Pty, name: &str) {
    let text = x.text();
    let rows: Vec<&str> = text
        .lines()
        .filter(|l| {
            l.trim_start()
                .trim_start_matches(['▾', '▸'])
                .trim_start()
                .starts_with(['●', '○', '◐'])
        })
        .collect();
    let at = rows
        .iter()
        .position(|l| l.split_whitespace().any(|w| w == name))
        .unwrap_or_else(|| panic!("{name} is not listed on\n{text}"));
    x.send(&"\x1b[B".repeat(at));
    x.send("\r");
}

fn capture(name: &str, text: &str) {
    if let Some(dir) = std::env::var_os("X100_SCREENS") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let text: Vec<&str> = text.lines().map(str::trim_end).collect();
        std::fs::write(dir.join(format!("{name}.txt")), text.join("\n") + "\n").unwrap();
    }
}

#[test]
fn the_full_screen_runs_in_a_terminal_and_the_next_run_opens_the_same_project() {
    let run = Run::start();
    run.long_waits();
    let mut x = Pty::spawn(&run);

    let text = x.wait_for("the first screen", |s| s.contains("Sources"));
    capture("first-run", &text);
    x.send("\rFernleaf\r");
    x.wait_for("the project opens", |s| s.contains("x100 · Fernleaf"));
    let dir = run
        .rt
        .block_on(run.client.wait_for(WAIT, |s| {
            s.projects
                .values()
                .find_map(|p| p.project()?.code_dir.clone())
        }))
        .expect("the project has its folder");
    commit_files(&dir, &[("specs/brief.md", FERNLEAF_SPEC)], "The brief");
    x.send("Launch Fernleaf\nA landing page for Fernleaf, a plant shop, with a waitlist.\r");
    let text = x.wait_for("the project lead's answer", |s| {
        s.contains("x100 · Fernleaf")
            && s.contains("Fernleaf it is")
            && s.contains("      Launch Fernleaf")
    });
    assert!(!text.contains("You "), "{text}");
    let project = *run
        .client
        .state()
        .projects
        .keys()
        .next()
        .expect("the daemon holds a project");
    run.settle(project);
    let text = x.wait_for("the question is asked", |s| {
        s.contains("(asks you)") && s.contains("Forest greens or ocean blues?")
    });
    capture("chat", &text);

    x.send("\t");
    let p = run.client.project(project).unwrap();
    let names: Vec<String> = p.agents().map(|a| a.name.clone()).collect();
    let text = x.wait_for(
        "the Agents tab with every agent and the Specs tab shown",
        |s| {
            s.contains("Enter opens its thread.")
                && s.contains("3 Specs")
                && names.iter().all(|n| s.contains(n.as_str()))
        },
    );
    capture("agents", &text);
    x.send("3");
    let text = x.wait_for("the Specs tab", |s| s.contains("#launch"));
    capture("specs", &text);
    x.send("4");
    let text = x.wait_for("the Tasks tab", |s| {
        s.contains("finished tasks: f shows them")
    });
    capture("tasks", &text);
    x.send("5");
    let text = x.wait_for("the Budget tab", |s| {
        s.contains("spent of this project's $100.00 budget")
    });
    capture("budget", &text);
    x.send("6");
    let text = x.wait_for("the Log tab", |s| {
        s.contains("Compact outcomes")
            && (s.contains("Completed:") || s.contains("finished a turn"))
    });
    capture("log", &text);
    x.send("8");
    let text = x.wait_for("the Settings tab", |s| {
        s.contains("Ask me about") && s.contains("each agent's next lease")
    });
    capture("settings", &text);

    x.send("2");
    x.wait_for("the Agents tab", |s| s.contains("Enter opens its thread."));
    open_row(&mut x, "Migrations");
    let text = x.wait_for("Migrations' thread, its fold naming what it holds", |s| {
        s.contains(" · ended")
            && s.contains("≡ A new run, a system prompt")
            && s.contains("2 inputs")
    });
    assert!(!text.contains("↳ Input"), "collapsed by default: {text}");
    assert!(
        !text.contains("agents active"),
        "the thread has no foot: {text}"
    );
    capture("agent-thread", &text);
    x.send("\r");
    let text = x.wait_for("Enter opens the fold", |s| s.contains("↳ Input"));
    capture("agent-thread-open", &text);
    x.send(&"\x1b[B".repeat(3));
    x.send("\r");
    x.wait_for("a row inside the fold opens", |s| {
        s.contains("Used 2 tools ▴")
    });
    x.send("w");
    let text = x.wait_for("its waits", |s| s.lines().any(|l| l.trim() == "WAITING"));
    capture("agent-waits", &text);

    x.send("\x1b\x1b\x1b");
    x.send("p");
    let text = x.wait_for("the list", |s| {
        s.contains("x100 · projects") && s.contains("Fernleaf")
    });
    capture("projects", &text);
    x.send("\r");
    x.wait_for("the project again", |s| s.contains("1 Chat"));
    x.send("\x1b[Z");
    let status = x.quit();
    assert!(status.success(), "{status:?}");

    let mut again = Pty::spawn(&run);
    let text = again.wait_for("the same project", |s| s.contains("x100 · Fernleaf"));
    assert!(!text.contains("Sources"), "{text}");
    assert!(
        text.contains("Ask me about"),
        "it opens on Settings: {text}"
    );
    let status = again.quit();
    assert!(status.success(), "{status:?}");
}
