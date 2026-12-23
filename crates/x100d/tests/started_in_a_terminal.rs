mod common;

use std::time::{Duration, Instant};

use common::*;
use portable_pty::{CommandBuilder, PtySize, native_pty_system};

fn terminal_of(pid: &str) -> String {
    let out = std::process::Command::new("ps")
        .args(["-o", "tty=", "-p", pid])
        .output()
        .unwrap();
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn eventually<T>(what: &str, mut look: impl FnMut() -> Option<T>) -> T {
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(found) = look() {
            return found;
        }
        assert!(Instant::now() < until, "timed out waiting until {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Start {
    ByAProgram,
    ByHand,
}

#[derive(Clone, Copy, PartialEq)]
enum End {
    Asked,
    TerminalClosed,
}

fn a_daemon_started_in_a_terminal_leaves_it(start: Start, end: End) {
    let env = Env::new();
    let pty = native_pty_system().openpty(PtySize::default()).unwrap();
    let mut command = if start == Start::ByHand {
        CommandBuilder::new(env!("CARGO_BIN_EXE_x100d"))
    } else {
        let mut shell = CommandBuilder::new("/bin/sh");
        shell.args(["-c", "\"$0\" \"$@\"; exit $?", env!("CARGO_BIN_EXE_x100d")]);
        shell
    };
    let fake = std::path::Path::new(env!("CARGO_BIN_EXE_x100d-fake-harness"));
    command.args(env.daemon_args(fake));
    command.env(x100d::NO_KEYCHAIN_ENV, "1");
    for (name, program) in no_integrations() {
        command.env(name, program);
    }
    let mut started = pty.slave.spawn_command(command).unwrap();
    let first = started.process_id().unwrap().to_string();
    let recorded = env.socket().with_file_name("x100d.pid");
    let daemon = eventually("the daemon says its pid", || {
        std::fs::read_to_string(&recorded)
            .ok()
            .map(|pid| pid.trim().to_owned())
            .filter(|pid| !pid.is_empty())
    });
    assert!(
        !terminal_of(&first).contains('?'),
        "what was started has the terminal"
    );
    assert!(
        terminal_of(&daemon).contains('?'),
        "the daemon has {}",
        terminal_of(&daemon)
    );
    match end {
        End::Asked => {
            let mut shown = pty.master.try_clone_reader().unwrap();
            std::thread::spawn(move || std::io::copy(&mut shown, &mut std::io::sink()));
            let asked = match start {
                Start::ByHand => &first,
                Start::ByAProgram => &daemon,
            };
            let killed = std::process::Command::new("kill").arg(asked).status();
            assert!(killed.unwrap().success());
            let ended = eventually("it ends", || started.try_wait().unwrap());
            assert!(ended.success(), "{ended:?}");
        }
        End::TerminalClosed => {
            drop(pty);
            eventually("it ends", || started.try_wait().unwrap());
        }
    }
    eventually("the daemon ended too", || {
        terminal_of(&daemon).is_empty().then_some(())
    });
}

#[test]
fn a_daemon_a_program_starts_from_a_terminal_leaves_it() {
    a_daemon_started_in_a_terminal_leaves_it(Start::ByAProgram, End::Asked);
}

#[test]
fn a_daemon_started_by_hand_leaves_the_terminal_and_still_ends_with_it() {
    a_daemon_started_in_a_terminal_leaves_it(Start::ByHand, End::Asked);
}

#[test]
fn a_daemon_started_by_hand_ends_when_its_terminal_is_closed() {
    a_daemon_started_in_a_terminal_leaves_it(Start::ByHand, End::TerminalClosed);
}
