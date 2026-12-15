mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::*;
use x100_remote::standin::Standin;
use x100_remote::{
    Address, Chunk, Found, Lifeline, NotRun, Outcome, RunError, Ssh, Stream, Target,
};

struct Mac {
    standin: Standin,
    ssh: Ssh,
    target: Target,
    folder: tempfile::TempDir,
}

impl Mac {
    async fn new() -> Mac {
        Mac::with(Lifeline::default()).await
    }

    async fn with(lifeline: Lifeline) -> Mac {
        let folder = tempfile::tempdir().unwrap();
        let standin = Standin::in_folder(&folder.path().join("mac"));
        let ssh = Ssh::open(&folder.path().join("data"))
            .unwrap()
            .with_programs(standin.programs())
            .with_lifeline(lifeline);
        let address = Address {
            host: "mini.local".parse().unwrap(),
            user: Some("ant".parse().unwrap()),
            port: None,
        };
        let target = confirmed(&ssh, address).await;
        Mac {
            standin,
            ssh,
            target,
            folder,
        }
    }

    fn home(&self) -> PathBuf {
        self.standin.home()
    }

    fn pid_in(&self, name: &str) -> String {
        let pid = fs::read_to_string(self.home().join(name)).unwrap();
        assert!(pid.trim().parse::<u32>().is_ok(), "{name} holds {pid:?}");
        pid.trim().to_owned()
    }
}

impl Drop for Mac {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            assert_eq!(self.standin.wrong_calls(), Vec::<String>::new());
        }
    }
}

fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

fn is_alive(pid: &str) -> bool {
    let shown = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", pid])
        .output()
        .unwrap();
    let state = text_of(&shown.stdout);
    !state.trim().is_empty() && !state.trim().starts_with('Z')
}

const LEAVES_A_CHILD: &str = "sleep 300 & echo $! >child; echo $$ >own; echo ready;";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_gives_its_exit_code_and_its_two_outputs_alone() {
    let mac = Mac::new().await;
    let (outcome, output) = run(
        &mac.ssh,
        &mac.target,
        &command("echo out; echo err >&2; exit 7"),
    )
    .await
    .unwrap();
    assert_eq!(outcome, Outcome::Exited(7));
    assert_eq!(text_of(&output.stdout.bytes), "out\n");
    assert_eq!(text_of(&output.stderr.bytes), "err\n");
    assert!(!output.stdout.cut && !output.stderr.cut);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_that_exits_255_is_not_taken_for_a_failure_of_ssh() {
    let mac = Mac::new().await;
    let words = "echo 'mini: Permission denied (publickey).' >&2; exit 255";
    let (outcome, _) = run(&mac.ssh, &mac.target, &command(words)).await.unwrap();
    assert_eq!(outcome, Outcome::Exited(255));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn output_reaches_the_sink_while_the_command_runs() {
    let mac = Mac::new().await;
    let go = mac.home().join("go");
    let mut sink = |chunk: Chunk<'_>| {
        if chunk.bytes.starts_with(b"one") {
            fs::write(&go, "").unwrap();
        }
    };
    let waits = command("echo one; while [ ! -e go ]; do sleep 0.1; done; echo two");
    let (outcome, output) = mac
        .ssh
        .run(&mac.target, &waits, &mut sink, std::future::pending())
        .await
        .unwrap();
    assert_eq!(outcome, Outcome::Exited(0));
    assert_eq!(text_of(&output.stdout.bytes), "one\ntwo\n");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_sees_the_accounts_own_surroundings_and_nothing_of_x100() {
    let mac = Mac::new().await;
    let shows = "umask; trap; env | sed 's/=.*//' | sort | tr '\\n' ' '; ls /dev/fd/ | grep -v '^[012]$' | wc -l";
    let here = std::process::Command::new("env")
        .args(["-i", "HOME=/", "USER=x"])
        .arg(format!("PATH={}", std::env::var("PATH").unwrap()))
        .args([
            "/bin/sh",
            "-c",
            &format!("cd / && /bin/sh -c {}", quoted(shows)),
        ])
        .output()
        .unwrap();
    assert_eq!(
        stdout_of(&mac.ssh, &mac.target, shows).await,
        text_of(&here.stdout)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn much_output_on_both_streams_is_heard_in_full_and_kept_up_to_the_cap() {
    const EACH: usize = 3_000_000;
    let mac = Mac::new().await;
    let mut loud = command(&format!(
        "yes out | head -c {EACH}; yes err | head -c {EACH} >&2; yes out | head -c {EACH}; echo; echo last"
    ));
    loud.keep = 1000;
    let (mut heard_out, mut heard_err) = (0, 0);
    let mut sink = |chunk: Chunk<'_>| match chunk.stream {
        Stream::Stdout => heard_out += chunk.bytes.len(),
        Stream::Stderr => heard_err += chunk.bytes.len(),
    };
    let (outcome, output) = mac
        .ssh
        .run(&mac.target, &loud, &mut sink, std::future::pending())
        .await
        .unwrap();
    assert_eq!(outcome, Outcome::Exited(0));
    assert_eq!((heard_out, heard_err), (2 * EACH + 6, EACH));
    assert_eq!((output.stdout.bytes.len(), output.stdout.cut), (1000, true));
    assert_eq!((output.stderr.bytes.len(), output.stderr.cut), (1000, true));
    assert!(output.stdout.bytes.ends_with(b"\nlast\n"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_starts_in_its_directory_or_not_at_all() {
    let mac = Mac::new().await;
    fs::create_dir_all(mac.home().join("work/deep")).unwrap();
    let home = fs::canonicalize(mac.home()).unwrap();
    for (directory, expected) in [
        (".".to_owned(), home.clone()),
        ("work/deep".to_owned(), home.join("work/deep")),
        (home.join("work").display().to_string(), home.join("work")),
    ] {
        let mut shows = command("pwd -P");
        shows.directory = directory.parse().unwrap();
        let (_, output) = run(&mac.ssh, &mac.target, &shows).await.unwrap();
        assert_eq!(
            Path::new(text_of(&output.stdout.bytes).trim_end()),
            expected
        );
    }
    let mut nowhere = command("touch \"$HOME/ran\"");
    nowhere.directory = "missing".parse().unwrap();
    let not_run = run(&mac.ssh, &mac.target, &nowhere).await.unwrap_err();
    assert_eq!(not_run, RunError::NotRun(NotRun::NoDirectory));
    assert!(!mac.home().join("ran").exists());
    assert_eq!(
        mac.ssh.find(&mac.target, &nowhere.operation).await.unwrap(),
        Found::NotRun(NotRun::NoDirectory)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_timeout_ends_the_command_and_its_background_children() {
    let mac = Mac::new().await;
    let mut slow = command(&format!("{LEAVES_A_CHILD} sleep 300"));
    slow.limit = Duration::from_secs(2);
    let started = Instant::now();
    let (outcome, output) = run(&mac.ssh, &mac.target, &slow).await.unwrap();
    assert_eq!(outcome, Outcome::TimedOut);
    assert!(started.elapsed() >= Duration::from_secs(2));
    assert_eq!(text_of(&output.stdout.bytes), "ready\n");
    assert!(!is_alive(&mac.pid_in("child")));
    assert!(!is_alive(&mac.pid_in("own")));
    assert_eq!(
        mac.ssh.find(&mac.target, &slow.operation).await.unwrap(),
        Found::Over(Outcome::TimedOut)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_asks_with_term_and_after_five_seconds_kills() {
    let mac = Mac::new().await;
    let stubborn = command(
        "trap 'date +%s >asked' TERM; echo $$ >own; echo ready; while :; do sleep 0.2; date +%s >last; done",
    );
    let (outcome, _) = run_until_heard(&mac.ssh, &mac.target, &stubborn, "ready")
        .await
        .unwrap();
    assert_eq!(outcome, Outcome::Stopped);
    assert!(!is_alive(&mac.pid_in("own")));
    let asked: u64 = mac.pid_in("asked").parse().unwrap();
    let last: u64 = mac.pid_in("last").parse().unwrap();
    assert!((4..=8).contains(&(last - asked)), "{}", last - asked);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dropped_link_ends_the_group_and_is_found_out_later() {
    let mac = Mac::new().await;
    let long = command(&format!("{LEAVES_A_CHILD} sleep 300"));
    drop_once_heard(&mac.ssh, &mac.target, &long, "ready").await;
    assert_eq!(
        over(&mac.ssh, &mac.target, &long.operation).await,
        Found::Over(Outcome::LinkDropped)
    );
    assert!(!is_alive(&mac.pid_in("child")));
    assert!(!is_alive(&mac.pid_in("own")));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_link_that_falls_silent_ends_the_group_and_one_that_beats_does_not() {
    let silent = Mac::with(Lifeline {
        beat: Duration::from_secs(600),
        silence: Duration::from_secs(2),
    })
    .await;
    let (outcome, _) = run(
        &silent.ssh,
        &silent.target,
        &command(&format!("{LEAVES_A_CHILD} sleep 300")),
    )
    .await
    .unwrap();
    assert_eq!(outcome, Outcome::LinkDropped);
    assert!(!is_alive(&silent.pid_in("child")));

    let beating = Mac::with(Lifeline {
        beat: Duration::from_millis(500),
        silence: Duration::from_secs(3),
    })
    .await;
    let (outcome, _) = run(&beating.ssh, &beating.target, &command("sleep 7"))
        .await
        .unwrap();
    assert_eq!(outcome, Outcome::Exited(0));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_that_ends_takes_its_background_children_with_it() {
    let mac = Mac::new().await;
    let leaves = command(&format!("{LEAVES_A_CHILD} exit 4"));
    let (outcome, _) = run(&mac.ssh, &mac.target, &leaves).await.unwrap();
    assert_eq!(outcome, Outcome::Exited(4));
    assert!(!is_alive(&mac.pid_in("child")));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_process_that_left_the_group_with_the_output_open_holds_nothing_up() {
    let mac = Mac::new().await;
    let escapes = command(
        "perl -e 'setpgrp(0, 0); exec \"sleep\", \"20\"' & echo $! >child; sleep 0.5; echo done",
    );
    let started = Instant::now();
    let (outcome, output) = run(&mac.ssh, &mac.target, &escapes).await.unwrap();
    assert_eq!(outcome, Outcome::Exited(0));
    assert_eq!(text_of(&output.stdout.bytes), "done\n");
    assert!(started.elapsed() < Duration::from_secs(15));
    let child = mac.pid_in("child");
    assert!(is_alive(&child));
    let killed = std::process::Command::new("kill").arg(&child).status();
    assert!(killed.unwrap().success());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_that_signals_its_own_group_is_still_recorded() {
    let mac = Mac::new().await;
    let (outcome, _) = run(&mac.ssh, &mac.target, &command("kill 0; sleep 300"))
        .await
        .unwrap();
    assert_eq!(outcome, Outcome::Exited(143));
    let (outcome, _) = run(&mac.ssh, &mac.target, &command("kill -9 0; sleep 300"))
        .await
        .unwrap();
    assert_eq!(outcome, Outcome::Exited(137));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_that_kills_its_holder_leaves_nothing_behind() {
    let mac = Mac::new().await;
    let kills = command(&format!("{LEAVES_A_CHILD} kill -9 $PPID; sleep 300"));
    let (outcome, _) = run(&mac.ssh, &mac.target, &kills).await.unwrap();
    assert_eq!(outcome, Outcome::Exited(137));
    assert!(!is_alive(&mac.pid_in("child")));
    assert!(!is_alive(&mac.pid_in("own")));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_that_removes_its_record_is_still_ended() {
    let mac = Mac::new().await;
    let mut removes = command(&format!("{LEAVES_A_CHILD} rm -rf .x100-remote; sleep 300"));
    removes.limit = Duration::from_secs(2);
    let ended = run(&mac.ssh, &mac.target, &removes);
    let ended = tokio::time::timeout(Duration::from_secs(20), ended).await;
    let left = [mac.pid_in("child"), mac.pid_in("own")].map(|pid| is_alive(&pid));
    assert_eq!(left, [false, false]);
    let Ok(Err(RunError::Lost { said, .. })) = ended else {
        panic!("nothing says how it ended: {ended:?}");
    };
    assert!(said.contains("no record"), "{said}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_operation_is_never_started_twice() {
    let mac = Mac::new().await;
    let once = command("echo ran >>runs");
    assert_eq!(
        run(&mac.ssh, &mac.target, &once).await.unwrap().0,
        Outcome::Exited(0)
    );
    assert_eq!(
        run(&mac.ssh, &mac.target, &once).await.unwrap_err(),
        RunError::NotRun(NotRun::AlreadyStarted)
    );
    assert_eq!(
        fs::read_to_string(mac.home().join("runs")).unwrap(),
        "ran\n"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_is_found_running_then_ended_from_another_call() {
    let mac = Mac::new().await;
    assert_eq!(
        mac.ssh.find(&mac.target, &operation()).await.unwrap(),
        Found::Unknown
    );
    let long = command(&format!("{LEAVES_A_CHILD} sleep 300"));
    let first = run(&mac.ssh, &mac.target, &long);
    let second = async {
        while !mac.home().join("own").exists() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let other = Ssh::open(&mac.folder.path().join("data"))
            .unwrap()
            .with_programs(mac.standin.programs());
        let found = other.find(&mac.target, &long.operation).await.unwrap();
        let ended = other.end(&mac.target, &long.operation).await.unwrap();
        (found, ended)
    };
    let (first, (found, ended)) = tokio::join!(first, second);
    assert_eq!(found, Found::Running);
    assert_eq!(ended, Found::Over(Outcome::Stopped));
    assert_eq!(first.unwrap().0, Outcome::Stopped);
    assert!(!is_alive(&mac.pid_in("child")));
    assert_eq!(
        mac.ssh.end(&mac.target, &long.operation).await.unwrap(),
        Found::Over(Outcome::Stopped)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_group_id_that_now_belongs_to_another_process_is_left_alone() {
    use std::os::unix::process::CommandExt;
    let mac = Mac::new().await;
    let mut stranger = std::process::Command::new("sleep")
        .arg("300")
        .process_group(0)
        .spawn()
        .unwrap();
    let operation = operation();
    let record = mac.home().join(".x100-remote").join(operation.as_str());
    fs::create_dir_all(&record).unwrap();
    fs::write(record.join("group"), format!("{}\n", stranger.id())).unwrap();
    assert_eq!(
        mac.ssh.end(&mac.target, &operation).await.unwrap(),
        Found::Unknown
    );
    let alive = stranger.try_wait().unwrap().is_none();
    stranger.kill().unwrap();
    stranger.wait().unwrap();
    assert!(alive);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn records_older_than_a_week_are_removed_unless_they_still_run() {
    let mac = Mac::new().await;
    let records = mac.home().join(".x100-remote");
    let aged = |name: &str, days: u64| {
        let when = std::time::SystemTime::now() - Duration::from_secs(days * 24 * 3600 + 60);
        let folder = fs::File::open(records.join(name)).unwrap();
        folder.set_modified(when).unwrap();
    };
    let old = command("true");
    let young = command("true");
    for each in [&old, &young] {
        run(&mac.ssh, &mac.target, each).await.unwrap();
    }
    aged(old.operation.as_str(), 8);
    aged(young.operation.as_str(), 6);
    let running = command("echo ready; while [ ! -e cleaned ]; do sleep 0.1; done");
    let first = run(&mac.ssh, &mac.target, &running);
    let second = async {
        let group = records.join(running.operation.as_str()).join("beat");
        while !group.exists() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        aged(running.operation.as_str(), 8);
        let removed = mac.ssh.clean(&mac.target).await.unwrap();
        fs::write(mac.home().join("cleaned"), "").unwrap();
        removed
    };
    let (first, removed) = tokio::join!(first, second);
    assert_eq!(removed, [old.operation.as_str()]);
    assert_eq!(first.unwrap().0, Outcome::Exited(0));
    assert!(!records.join(old.operation.as_str()).exists());
    assert!(records.join(young.operation.as_str()).exists());
}
