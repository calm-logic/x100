mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant};

use common::*;
use x100_remote::{Ending, Found, NotRun, Outcome, RunError, Ssh, Survivors};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_process_in_a_group_of_its_own_is_ended_too() {
    let mac = Mac::new().await;
    let own_group = "perl -e 'setpgrp(0, 0); exec \"sleep\", \"290\"'";
    let mut foreground = command(&format!("{own_group} & echo $! >child; wait"));
    foreground.limit = seconds(2);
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
    let brew = own.join("brew");
    fs::write(&brew, "#!/bin/sh\nprintf '%s\\n' \"$*\"\n").unwrap();
    fs::set_permissions(&brew, fs::Permissions::from_mode(0o755)).unwrap();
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
    let mut short = command("echo hi");
    short.limit = seconds(2);
    let started = Instant::now();
    let (outcome, output) = run(&mac.ssh, &mac.target, &short).await.unwrap();
    assert_eq!(outcome, Outcome::Exited(0));
    assert_eq!(text_of(&output.stdout.bytes), "hi\n");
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
    fs::set_permissions(record, fs::Permissions::from_mode(0o700)).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_that_ran_is_never_said_not_to_have_run() {
    let mac = Mac::new().await;
    let hides = command(&format!(
        "touch ran; {REMOVES_THE_RECORDS} kill -9 $PPID; sleep 300"
    ));
    let ended = run(&mac.ssh, &mac.target, &hides).await;
    assert!(mac.home().join("ran").exists());
    assert!(!matches!(ended, Err(RunError::NotRun(_))), "{ended:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_limit_is_kept_by_the_clock_and_not_by_counting_naps() {
    let mac = Mac::new().await;
    mac.standin.replace_tool(
        "date",
        "exec perl -MTime::HiRes=clock_gettime,CLOCK_MONOTONIC -e 'print int(clock_gettime(CLOCK_MONOTONIC))'",
    );
    mac.standin.replace_tool(
        "sleep",
        "case $1 in 1) set -- 3 ;; esac; PATH=/usr/bin:/bin; exec sleep \"$@\"",
    );
    let mut long = command("sleep 300");
    long.limit = seconds(8);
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
    steps.limit = seconds(30);
    let (outcome, output) = run(&mac.ssh, &mac.target, &steps).await.unwrap();
    assert_eq!(outcome, Outcome::Exited(0));
    assert_eq!(text_of(&output.stdout.bytes), "done\n");
}

const LOOKS: &str = "case \"$*\" in *-A*) ;; *) exec /bin/ps \"$@\" ;; esac\n\
                     [ -e \"$HOME/broken\" ] || exec /bin/ps \"$@\"\n\
                     [ -e \"$HOME/once\" ] && rm \"$HOME/broken\"\n";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_bad_look_at_the_processes_forgets_none_of_them() {
    for broken in [
        "exit 1",
        "/bin/ps \"$@\" | head -n 3",
        "/bin/ps \"$@\" | sed 's/[0-9:-]*$/-1:-1/'",
        "echo out of memory",
    ] {
        let mac = Mac::new().await;
        mac.standin.replace_tool("ps", &format!("{LOOKS}{broken}"));
        let own_group = "perl -e 'setpgrp(0, 0); exec \"sleep\", \"290\"'";
        let leaves = command(&format!(
            "({own_group} & echo $! >child; sleep 2); sleep 1; touch once broken; \
             while [ -e broken ]; do sleep 0.1; done; echo ok"
        ));
        let (outcome, _) = run(&mac.ssh, &mac.target, &leaves).await.unwrap();
        assert_eq!(outcome, Outcome::Exited(0), "{broken}");
        let child = mac.pid_in("child");
        let alive = is_alive(&child);
        if alive {
            kill(&child);
        }
        assert!(!alive, "{broken}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_end_that_cannot_be_checked_says_so_and_is_made_good_later() {
    let mac = Mac::new().await;
    mac.standin.replace_tool("ps", &format!("{LOOKS}exit 1"));
    let once_listed = "until grep -q \" $(cat child):\" .x100-remote/*/list; do sleep 0.1; done;";
    let mut slow = command(&format!(
        "{LEAVES_A_CHILD} {once_listed} touch broken; sleep 300"
    ));
    slow.limit = seconds(6);
    let mut unheard = |_: x100_remote::Chunk<'_>| {};
    let never = std::future::pending();
    let ended = mac.ssh.run(&mac.target, &slow, &mut unheard, never).await;
    let pids = ["child", "own"].map(|name| mac.pid_in(name));
    let alive = pids.iter().all(|pid| is_alive(pid));
    fs::remove_file(mac.home().join("broken")).unwrap();
    for _ in 0..50 {
        if !pids.iter().any(|pid| is_alive(pid)) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let left: Vec<&String> = pids.iter().filter(|pid| is_alive(pid)).collect();
    for pid in &left {
        kill(pid);
    }
    let (ending, _) = ended.unwrap();
    assert_eq!(ending.outcome, Outcome::TimedOut);
    assert!(alive, "a process was signalled without a look");
    assert!(
        ending.to_string().contains("could not all be checked"),
        "{ending}"
    );
    assert_eq!(left, Vec::<&String>::new());
    assert_eq!(
        found_once_counted(&mac, &slow).await,
        ended_as(Outcome::TimedOut)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dropped_link_is_told_from_a_dead_listener_however_slow_the_machine() {
    let mac = Mac::new().await;
    mac.standin.replace_tool(
        "ps",
        "case \"$*\" in *-A*etime=*) sleep 1.1 ;; esac; exec /bin/ps \"$@\"",
    );
    let long = command("sleep 3; echo ready; sleep 300");
    drop_once_heard(&mac.ssh, &mac.target, &long, "ready").await;
    assert_eq!(
        over(&mac.ssh, &mac.target, &long.operation).await,
        ended_as(Outcome::LinkDropped)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_holder_left_alone_goes_by_itself() {
    let mac = Mac::new().await;
    mac.standin.replace_tool(
        "perl",
        "case \"$2\" in 'sleep 3600') shift 2; set -- -e 'sleep 3' \"$@\" ;; esac; exec /usr/bin/perl \"$@\"",
    );
    let long = command("echo $$ >own; while [ ! -e go ]; do sleep 0.1; done");
    let kills = async {
        while !mac.home().join("own").exists() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let mine = x100s_own(|| marked(&long.operation)).await;
        for which in [SUPERVISOR, TICKER] {
            kill(&mine[which]);
        }
        fs::write(mac.home().join("go"), "").unwrap();
        tokio::time::sleep(Duration::from_secs(6)).await;
        let left = marked(&long.operation);
        if let Some(holder) = left.last() {
            kill(holder);
        }
        left
    };
    let (_, left) = tokio::join!(run(&mac.ssh, &mac.target, &long), kills);
    assert_eq!(left, Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_operation_whose_record_is_removed_while_it_runs_never_starts_again() {
    let mac = Mac::new().await;
    let once = command(&format!(
        "echo ran >>runs; {REMOVES_THE_RECORDS} while [ ! -e go ]; do sleep 0.1; done"
    ));
    let second = async {
        while !mac.home().join("runs").exists() || mac.home().join(".x100-remote").exists() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let lets_go = async {
            tokio::time::sleep(Duration::from_secs(2)).await;
            fs::write(mac.home().join("go"), "").unwrap();
        };
        tokio::join!(run(&mac.ssh, &mac.target, &once), lets_go).0
    };
    let (first, second) = tokio::join!(run(&mac.ssh, &mac.target, &once), second);
    let runs = fs::read_to_string(mac.home().join("runs")).unwrap();
    assert_eq!(runs, "ran\n");
    assert_eq!(second, Err(RunError::AlreadyStarted));
    assert_eq!(first.unwrap().0, Outcome::Exited(0));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_runs_processes_never_end_another_runs() {
    use std::os::unix::process::CommandExt;
    let mac = Mac::with(QUICK).await;
    let long = command(&format!("{LEAVES_A_CHILD} sleep 300"));
    let poses = "while [ ! -e \"$2\" ]; do sleep 0.1; done; \
                 exec /bin/sh -c 'read -r _' \"x100-remote:$1;holder 99999999 \"";
    let mut other = std::process::Command::new("/bin/sh")
        .args(["-c", poses, "other", long.operation.as_str()])
        .arg(mac.home().join("own"))
        .stdin(std::process::Stdio::piped())
        .process_group(0)
        .spawn()
        .unwrap();
    let stranger = other.id().to_string();
    let kills = async {
        while !mac.home().join("own").exists() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let look = || {
            let mut mine = marked(&long.operation);
            mine.retain(|pid| *pid != stranger);
            mine
        };
        kill(&x100s_own(look).await[SUPERVISOR]);
    };
    let (ended, ()) = tokio::join!(run(&mac.ssh, &mac.target, &long), kills);
    let unharmed = other.try_wait().unwrap().is_none();
    let _ = other.kill();
    other.wait().unwrap();
    let left: Vec<String> = ["child", "own"]
        .map(|name| mac.pid_in(name))
        .into_iter()
        .filter(|pid| is_alive(pid))
        .collect();
    for pid in &left {
        kill(pid);
    }
    assert!(unharmed, "the other run's holder was ended");
    assert_eq!(left, Vec::<String>::new());
    assert_eq!(ended.unwrap().0, Outcome::Unwatched);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reason_to_end_that_comes_before_the_holder_still_ends_the_command() {
    for (sends, why) in [
        (STOPS_AT_ONCE, Outcome::Stopped),
        (BEATS_THEN_STOPS, Outcome::Stopped),
        (ENDS_AT_ONCE, Outcome::LinkDropped),
    ] {
        for perl in ["", "sleep 1; "] {
            let mac = Mac::new().await;
            mac.standin
                .replace_tool("perl", &format!("{perl}exec /usr/bin/perl \"$@\""));
            let programs =
                right_behind_the_script(mac.folder.path(), &mac.standin.programs(), sends);
            let ssh = Ssh::open(&mac.folder.path().join("data"))
                .unwrap()
                .with_programs(programs);
            let long = command(&format!("{LEAVES_A_CHILD} sleep 300"));
            let ended = run(&ssh, &mac.target, &long).await;
            let left = ended_by_itself(|| marked(&long.operation)).await;
            let alive = mac.alive_in(&["own", "child"]);
            for pid in alive.iter().chain(&left) {
                let _ = std::process::Command::new("kill")
                    .args(["-9", pid])
                    .status();
            }
            assert_eq!((&alive, &left), (&vec![], &vec![]), "{sends} {perl}");
            assert_eq!(ended.unwrap().0, why, "{sends} {perl}");
            assert_eq!(
                mac.ssh.find(&mac.target, &long.operation).await.unwrap(),
                ended_as(why),
                "{sends} {perl}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_stopped_before_it_starts_never_starts() {
    let mac = Mac::new().await;
    mac.standin.replace_tool(
        "sleep",
        "case $1 in 5) set -- 60 ;; esac; PATH=/usr/bin:/bin; exec sleep \"$@\"",
    );
    fs::write(mac.home().join(".profile"), "touch asked; sleep 30\n").unwrap();
    let late = command("touch ran; sleep 300");
    let mut unheard = |_: x100_remote::Chunk<'_>| {};
    let stop = mac.until_there_is("asked");
    let ended = mac.ssh.run(&mac.target, &late, &mut unheard, stop).await;
    assert_eq!(whole(ended.unwrap().0), Outcome::Stopped);
    assert!(!mac.home().join("ran").exists());
    let left = ended_by_itself(|| marked(&late.operation)).await;
    assert_eq!(left, Vec::<String>::new());
}

const ORPHAN_IN_ITS_OWN_GROUP: &str = "(perl -e 'setpgrp(0, 0); exec \"sleep\", \"290\"' & \
                                       echo $! >child; sleep 2); echo $$ >own; sleep 2;";

async fn until_ended(mac: &Mac) -> Vec<String> {
    let left = ended_by_itself(|| mac.alive_in(&["own", "child"])).await;
    for pid in &left {
        kill(pid);
    }
    left
}

async fn found_once_counted(mac: &Mac, run: &x100_remote::Run) -> Found {
    let uncounted = |found: &Found| matches!(found, Found::Over(ending) if ending.survivors == Survivors::Unknown);
    let mut found = over(&mac.ssh, &mac.target, &run.operation).await;
    for _ in 0..20 {
        if !uncounted(&found) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
        found = over(&mac.ssh, &mac.target, &run.operation).await;
    }
    found
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_ticker_ends_what_the_killed_supervisor_had_found() {
    let mac = Mac::with(QUICK).await;
    let long = command(&format!("{ORPHAN_IN_ITS_OWN_GROUP} touch ready; sleep 300"));
    let kills = async {
        mac.until_there_is("ready").await;
        kill(&x100s_own(|| marked(&long.operation)).await[SUPERVISOR]);
    };
    let (ended, ()) = tokio::join!(run(&mac.ssh, &mac.target, &long), kills);
    assert_eq!(until_ended(&mac).await, Vec::<String>::new());
    assert_eq!(ended.unwrap().0, Outcome::Unwatched);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unknown_count_becomes_a_number_only_once_everything_found_is_ended() {
    for (last, why) in [
        ("sleep 300", Outcome::TimedOut),
        ("kill -9 $PPID; sleep 300", Outcome::Unwatched),
    ] {
        let mac = Mac::new().await;
        mac.standin.replace_tool("ps", &format!("{LOOKS}exit 1"));
        let mut long = command(&format!("{ORPHAN_IN_ITS_OWN_GROUP} touch broken; {last}"));
        if why == Outcome::TimedOut {
            long.limit = seconds(10);
        }
        let mut unheard = |_: x100_remote::Chunk<'_>| {};
        let never = std::future::pending();
        let ended = mac.ssh.run(&mac.target, &long, &mut unheard, never).await;
        let alive = mac.alive_in(&["own", "child"]).len();
        let restored = fs::remove_file(mac.home().join("broken"));
        let left = until_ended(&mac).await;
        assert!(
            restored.is_ok(),
            "{last}: the run ended before disabling the process table: {ended:?}, {restored:?}"
        );
        assert_eq!((alive, left), (2, vec![]), "{last}");
        let unknown = Ending {
            outcome: why,
            survivors: Survivors::Unknown,
        };
        assert_eq!(ended.unwrap().0, unknown, "{last}");
        assert_eq!(found_once_counted(&mac, &long).await, ended_as(why));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_ticker_that_was_left_no_list_gives_no_count() {
    let mac = Mac::with(QUICK).await;
    let long = command(&format!(
        "{ORPHAN_IN_ITS_OWN_GROUP} {REMOVES_THE_RECORDS} touch ready; sleep 300"
    ));
    let kills = async {
        mac.until_there_is("ready").await;
        kill(&x100s_own(|| marked(&long.operation)).await[SUPERVISOR]);
    };
    let mut unheard = |_: x100_remote::Chunk<'_>| {};
    let never = std::future::pending();
    let run = mac.ssh.run(&mac.target, &long, &mut unheard, never);
    let (ended, ()) = tokio::join!(run, kills);
    let own = ended_by_itself(|| mac.alive_in(&["own"])).await;
    let child = mac.alive_in(&["child"]);
    for pid in own.iter().chain(&child) {
        kill(pid);
    }
    assert_eq!(own, Vec::<String>::new());
    assert_eq!(
        child.len(),
        1,
        "the test needs a process that cannot be found"
    );
    assert_eq!(
        ended.unwrap().0,
        Ending {
            outcome: Outcome::Unwatched,
            survivors: Survivors::Unknown,
        }
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_that_looks_as_the_first_run_ends_never_runs_it_again() {
    let mac = Mac::new().await;
    mac.standin.replace_tool(
        "ps",
        "case \"$*\" in '-A -ww -o args=') ;; *) exec /bin/ps \"$@\" ;; esac\n\
         [ -e \"$HOME/runs\" ] || exec /bin/ps \"$@\"\n\
         touch \"$HOME/looks\"; while [ ! -e \"$HOME/look\" ]; do sleep 0.1; done; exec /bin/ps \"$@\"",
    );
    let once = command(
        "echo ran >>runs; until rm -rf .x100-remote; do :; done; touch ready; \
         while [ ! -e go ]; do sleep 0.1; done",
    );
    let first = async {
        let ended = run(&mac.ssh, &mac.target, &once).await;
        fs::write(mac.home().join("look"), "").unwrap();
        ended
    };
    let second = async {
        mac.until_there_is("ready").await;
        let lets_go = async {
            mac.until_there_is("looks").await;
            fs::write(mac.home().join("go"), "").unwrap();
        };
        tokio::join!(run(&mac.ssh, &mac.target, &once), lets_go).0
    };
    let (first, second) = tokio::join!(first, second);
    assert_eq!(first.unwrap().0, Outcome::Exited(0));
    let runs = fs::read_to_string(mac.home().join("runs")).unwrap();
    assert_eq!(runs, "ran\n");
    assert_eq!(second, Err(RunError::AlreadyStarted));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_start_never_says_that_a_command_still_running_did_not_run() {
    for (replacement, answer) in [
        ("touch broken", RunError::Unchecked),
        ("touch .x100-remote", RunError::AlreadyStarted),
    ] {
        let mac = Mac::new().await;
        mac.standin.replace_tool("ps", &format!("{LOOKS}exit 1"));
        let once = command(&format!(
            "echo ran >>runs; mv .x100-remote hidden-records && {replacement} || touch setup-failed; touch ready; while [ ! -e go ]; do sleep 0.1; done"
        ));
        let second = async {
            mac.until_there_is("ready").await;
            let second = run(&mac.ssh, &mac.target, &once).await;
            let _ = fs::remove_file(mac.home().join("broken"));
            fs::write(mac.home().join("go"), "").unwrap();
            second
        };
        let (first, second) = tokio::join!(run(&mac.ssh, &mac.target, &once), second);
        assert!(!mac.home().join("setup-failed").exists(), "{replacement}");
        assert_eq!(first.unwrap().0, Outcome::Exited(0), "{replacement}");
        let runs = fs::read_to_string(mac.home().join("runs")).unwrap();
        assert_eq!(runs, "ran\n", "{replacement}");
        assert_eq!(second, Err(answer), "{replacement}");
    }
}

const SHOWS_THE_HOLDER_ALONE: &str = "case \"$*\" in *-A*etime=*) ;; *) exec /bin/ps \"$@\" ;; esac\n\
    holder=$(/bin/ps -A -ww -o pid= -o pgid= -o args= |\n\
      awk -v mark=\"x100-remote:$(cat \"$HOME/operation\");holder\" '$1 == $2 && index($0, mark) { print $1; exit }')\n\
    /bin/ps \"$@\" | awk -v holder=\"${holder:-none}\" '$3 != holder || $1 == holder'";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_that_starts_after_the_last_look_is_not_counted_as_gone() {
    let mac = Mac::new().await;
    mac.standin.replace_tool("ps", SHOWS_THE_HOLDER_ALONE);
    let long = command(&format!("{LEAVES_A_CHILD} sleep 300"));
    fs::write(mac.home().join("operation"), long.operation.as_str()).unwrap();
    let ended = run_until_heard(&mac.ssh, &mac.target, &long, "ready").await;
    let left = mac.alive_in(&["own", "child"]);
    for pid in &left {
        kill(pid);
    }
    assert_eq!(left, Vec::<String>::new());
    assert_eq!(ended.unwrap().0, Outcome::Stopped);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_holder_no_one_waits_for_any_more_starts_nothing() {
    let mac = Mac::new().await;
    mac.standin.replace_tool(
        "perl",
        "echo $PPID >launcher.new; mv launcher.new launcher; sleep 16; touch late; exec /usr/bin/perl \"$@\"",
    );
    let long = command("echo $$ >own; sleep 300");
    let kills = async {
        mac.until_there_is("launcher").await;
        kill(&mac.pid_in("launcher"));
    };
    let mut unheard = |_: x100_remote::Chunk<'_>| {};
    let never = std::future::pending();
    let run = mac.ssh.run(&mac.target, &long, &mut unheard, never);
    let (ended, ()) = tokio::join!(run, kills);
    mac.until_there_is("late").await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let left = ended_by_itself(|| marked(&long.operation)).await;
    for pid in left.iter().chain(&mac.alive_in(&["own"])) {
        kill(pid);
    }
    assert_eq!(left, Vec::<String>::new());
    assert!(!mac.home().join("own").exists());
    let unknown = Ending {
        outcome: Outcome::Unwatched,
        survivors: Survivors::Unknown,
    };
    assert_eq!(ended.unwrap().0, unknown);
}
