mod common;

use std::fs;
use std::time::{Duration, Instant};

use common::*;
use x100_remote::{Found, NotRun, Outcome, RunError};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_process_in_a_group_of_its_own_is_ended_too() {
    let mac = Mac::new().await;
    let own_group = "perl -e 'setpgrp(0, 0); exec \"sleep\", \"290\"'";
    let mut foreground = command(&format!("{own_group} & echo $! >child; wait"));
    foreground.limit = Duration::from_secs(2);
    let (outcome, _) = run(&mac.ssh, &mac.target, &foreground).await.unwrap();
    assert_eq!(outcome, Outcome::TimedOut);
    assert!(!is_alive(&mac.pid_in("child")));

    let left_behind = command(&format!("{own_group} & echo $! >left; sleep 2"));
    let (outcome, _) = run(&mac.ssh, &mac.target, &left_behind).await.unwrap();
    assert_eq!(outcome, Outcome::Exited(0));
    assert!(!is_alive(&mac.pid_in("left")));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_operation_ended_before_it_starts_never_starts() {
    let mac = Mac::new().await;
    let late = command("touch ran");
    mac.ssh.end(&mac.target, &late.operation).await.unwrap();
    let refused = run(&mac.ssh, &mac.target, &late).await;
    assert!(!mac.home().join("ran").exists());
    assert_eq!(refused, Err(RunError::NotRun(NotRun::EndedFirst)));
    assert_eq!(
        mac.ssh.find(&mac.target, &late.operation).await.unwrap(),
        Found::Barred
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn records_are_kept_a_whole_week_where_find_rounds_days_up() {
    let mac = Mac::new().await;
    mac.standin.replace_tool(
        "find",
        "for one; do shift; case $one in +6) one=+5 ;; esac; set -- \"$@\" \"$one\"; done; exec /usr/bin/find \"$@\"",
    );
    let kept = command("true");
    run(&mac.ssh, &mac.target, &kept).await.unwrap();
    let record = mac
        .home()
        .join(".x100-remote")
        .join(kept.operation.as_str());
    let when = std::time::SystemTime::now() - Duration::from_secs(6 * 24 * 3600 + 3600);
    fs::File::open(&record).unwrap().set_modified(when).unwrap();
    assert_eq!(
        mac.ssh.clean(&mac.target).await.unwrap(),
        Vec::<String>::new()
    );
    assert!(record.exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn whichever_of_x100s_own_processes_is_killed_the_command_is_ended() {
    for which in 0..6 {
        let mac = Mac::with(QUICK).await;
        let long = command(&format!("{LEAVES_A_CHILD} sleep 300"));
        let ready = mac.home().join("own");
        let kills = async {
            while !ready.exists() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            let mine = x100s_own(|| marked(&long.operation)).await;
            kill(&mine[which]);
        };
        let ((), run) = tokio::join!(kills, run(&mac.ssh, &mac.target, &long));
        assert_eq!(run.unwrap().0, Outcome::Unwatched, "{which}");
        assert_eq!(
            mac.ssh.find(&mac.target, &long.operation).await.unwrap(),
            ended_as(Outcome::Unwatched),
            "{which}"
        );
        for pid in ["child", "own"] {
            assert!(!is_alive(&mac.pid_in(pid)), "{which}: {pid}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_signal_to_the_whole_group_is_reported_as_the_commands_own_end() {
    let mac = Mac::new().await;
    let signals = command(
        "sh -c 'trap \"\" USR1; echo $$ >child; exec sleep 300' & sleep 1; kill -USR1 0; sleep 300",
    );
    let (outcome, _) = run(&mac.ssh, &mac.target, &signals).await.unwrap();
    let usr1 = if cfg!(target_os = "macos") { 30 } else { 10 };
    assert_eq!(outcome, Outcome::Exited(128 + usr1));
    assert!(!is_alive(&mac.pid_in("child")));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_finds_what_the_accounts_login_shell_finds() {
    let mac = Mac::new().await;
    let own = mac.home().join("own tools");
    fs::create_dir(&own).unwrap();
    fs::copy("/bin/echo", own.join("brew")).unwrap();
    fs::write(
        mac.home().join(".profile"),
        "echo noise; echo noise >&2; printf half; PATH=\"$HOME/own tools:$PATH\"; export PATH OTHER=1\n",
    )
    .unwrap();
    let (outcome, output) = run(&mac.ssh, &mac.target, &command("brew \"${OTHER-none}\""))
        .await
        .unwrap();
    assert_eq!(outcome, Outcome::Exited(0));
    assert_eq!(text_of(&output.stdout.bytes), "none\n");
    assert_eq!(text_of(&output.stderr.bytes), "");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_login_shell_that_hangs_or_fails_costs_seconds_and_leaves_nothing() {
    let mac = Mac::new().await;
    fs::write(
        mac.home().join(".profile"),
        "echo $$ >shell; sleep 300 & echo $! >child; wait\n",
    )
    .unwrap();
    let started = Instant::now();
    assert_eq!(stdout_of(&mac.ssh, &mac.target, "echo hi").await, "hi\n");
    assert!(started.elapsed() < Duration::from_secs(12));
    assert!(!is_alive(&mac.pid_in("child")));
    assert!(!is_alive(&mac.pid_in("shell")));
    fs::write(mac.home().join(".profile"), "exit 3\n").unwrap();
    let started = Instant::now();
    assert_eq!(stdout_of(&mac.ssh, &mac.target, "echo hi").await, "hi\n");
    assert!(started.elapsed() < Duration::from_secs(4));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_record_that_cannot_be_written_is_not_silence() {
    let mac = Mac::with(QUICK).await;
    let blocks = command("chmod 500 .x100-remote/*; sleep 7; echo still here");
    let (outcome, output) = run(&mac.ssh, &mac.target, &blocks).await.unwrap();
    assert_eq!(outcome, Outcome::Exited(0));
    assert_eq!(text_of(&output.stdout.bytes), "still here\n");
    let record = mac
        .home()
        .join(".x100-remote")
        .join(blocks.operation.as_str());
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(record, fs::Permissions::from_mode(0o700)).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_that_ran_is_never_said_not_to_have_run() {
    let mac = Mac::new().await;
    let hides = command("touch ran; rm -rf .x100-remote; kill -9 $PPID; sleep 300");
    let ended = run(&mac.ssh, &mac.target, &hides).await;
    assert!(mac.home().join("ran").exists());
    assert!(!matches!(ended, Err(RunError::NotRun(_))), "{ended:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_limit_is_kept_by_the_clock_and_not_by_counting_naps() {
    let mac = Mac::new().await;
    mac.standin.replace_tool(
        "sleep",
        "case $1 in 1) set -- 3 ;; esac; PATH=/usr/bin:/bin; exec sleep \"$@\"",
    );
    let mut long = command("sleep 300");
    long.limit = Duration::from_secs(8);
    let started = Instant::now();
    let (outcome, _) = run(&mac.ssh, &mac.target, &long).await.unwrap();
    assert_eq!(outcome, Outcome::TimedOut);
    let took = started.elapsed();
    assert!(
        took >= Duration::from_secs(8) && took < Duration::from_secs(16),
        "{took:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_clock_that_steps_by_a_day_ends_no_run() {
    let mac = Mac::new().await;
    mac.standin.replace_tool(
        "date",
        "now=$(/bin/date +%s); [ -e \"$HOME/stepped\" ] && now=$((now + 86400)); echo $now",
    );
    let mut steps = command("touch stepped; sleep 3; rm stepped; sleep 3; echo done");
    steps.limit = Duration::from_secs(30);
    let (outcome, output) = run(&mac.ssh, &mac.target, &steps).await.unwrap();
    assert_eq!(outcome, Outcome::Exited(0));
    assert_eq!(text_of(&output.stdout.bytes), "done\n");
}
