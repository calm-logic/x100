#[path = "../../../x100-sandbox/tests/common/available.rs"]
mod available;
#[path = "../common/mod.rs"]
mod common;
mod server;

use std::time::{Duration, Instant};

use common::*;
use server::Server;
use x100_remote::standin::quoted;
use x100_remote::{
    Chunk, Found, KeyError, NotRun, Outcome, Programs, RunError, Survivors, Target, Unreachable,
};

macro_rules! on_a_server {
    ($($name:ident),* $(,)?) => {
        mod container {
            $(
                #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
                async fn $name() {
                    if crate::available::unusable("containers", crate::available::containers_work()) {
                        return;
                    }
                    super::$name(crate::server::Server::start()).await
                }
            )*
        }
    };
}

on_a_server!(
    the_remote_side_is_as_close_to_a_mac_as_linux_gets,
    an_unconfirmed_key_is_refused_and_a_confirmed_one_works,
    a_changed_key_is_refused_as_changed,
    no_accepted_key_fails_at_once,
    ten_calls_open_one_connection_and_forgetting_closes_it,
    more_runs_at_once_than_one_connection_allows,
    runs_beyond_one_connections_sessions_are_out_of_reach_of_a_disconnect,
    an_unreadable_process_list_is_reported_and_made_good,
    a_reason_to_end_that_comes_before_the_holder_still_ends_the_command,
    the_ticker_ends_what_the_killed_supervisor_had_found,
    the_ticker_ends_what_a_killed_holder_left_while_the_list_was_unreadable,
    a_timeout_leaves_no_process,
    a_killed_client_is_found_out_later,
    a_lost_connection_is_reported_and_found_out_later,
    awkward_commands_and_directories_arrive_exactly,
    the_owners_config_cannot_weaken_a_call,
    a_machine_behind_another_is_not_scanned,
    a_machine_that_turns_callers_away_for_a_while_says_so,
    a_late_health_check_ends_no_run,
    whichever_of_x100s_own_processes_is_killed_the_command_is_ended,
    a_process_that_cannot_be_ended_is_counted,
    nothing_of_the_daemons_environment_reaches_the_machine,
    a_command_in_a_group_of_its_own_is_ended,
    an_operation_ended_before_it_starts_never_starts,
    commands_that_start_like_options_are_commands,
    the_login_shells_path_is_used_and_its_words_are_not_heard,
    a_full_disk_there_ends_no_run,
    a_shell_that_lies_about_the_host_key_is_not_believed,
);

async fn the_remote_side_is_as_close_to_a_mac_as_linux_gets(server: Server) {
    let target = confirmed(&server.ssh, server.address("box")).await;
    let version = stdout_of(&server.ssh, &target, "echo \"$BASH_VERSION $SHELL $0\"").await;
    assert_eq!(version, "3.2.57(1)-release /bin/zsh /bin/sh\n");
    let facts = server.ssh.probe(&target).await.unwrap();
    assert_eq!(facts.system, "Linux");
    assert_eq!(facts.user, "builder");
    assert_eq!(facts.home, "/home/builder");
}

async fn an_unconfirmed_key_is_refused_and_a_confirmed_one_works(server: Server) {
    let address = server.address("box");
    let offered = server.ssh.scan(&address).await.unwrap();
    assert!(offered.len() > 1, "{offered:?}");
    assert_eq!(offered[0].algorithm, "ssh-ed25519");
    let own = server.own_fingerprints();
    for key in &offered {
        assert!(own.contains(&key.fingerprint()), "{key:?}");
    }
    let target = Target {
        address: address.clone(),
        host_key: offered[0].clone(),
    };
    assert_eq!(
        server.ssh.probe(&target).await,
        Err(Unreachable::HostKeyUnknown)
    );
    assert_eq!(server.log_lines("Accepted"), 0);
    server
        .ssh
        .confirm(&address, &target.host_key)
        .await
        .unwrap();
    assert_eq!(server.known_hosts().lines().count(), 1);
    assert_eq!(stdout_of(&server.ssh, &target, "echo hi").await, "hi\n");
}

async fn a_changed_key_is_refused_as_changed(server: Server) {
    let target = confirmed(&server.ssh, server.address("box")).await;
    server.ssh.probe(&target).await.unwrap();
    server.ssh.disconnect(&target.address).await;
    server.change_host_keys();
    assert_eq!(
        server.ssh.probe(&target).await,
        Err(Unreachable::HostKeyChanged)
    );
    assert_eq!(
        run(&server.ssh, &target, &command("touch ran")).await,
        Err(RunError::NotRun(NotRun::Unreachable(
            Unreachable::HostKeyChanged
        )))
    );
    let again = confirmed(&server.ssh, server.address("box")).await;
    assert_eq!(stdout_of(&server.ssh, &again, "ls").await, "brew\nsmall\n");
}

async fn no_accepted_key_fails_at_once(server: Server) {
    let target = confirmed(&server.ssh, server.address("keyless")).await;
    let started = Instant::now();
    assert_eq!(
        server.ssh.probe(&target).await,
        Err(Unreachable::NoKeyAccepted)
    );
    assert!(started.elapsed() < Duration::from_secs(5));
}

async fn ten_calls_open_one_connection_and_forgetting_closes_it(server: Server) {
    let target = confirmed(&server.ssh, server.address("box")).await;
    for n in 0..10 {
        let said = stdout_of(&server.ssh, &target, &format!("echo {n}")).await;
        assert_eq!(said, format!("{n}\n"));
    }
    assert_eq!(server.log_lines("Accepted publickey"), 1);
    assert_eq!(server.sockets(), 1);
    server.ssh.forget(&target.address).await.unwrap();
    assert_eq!(server.sockets(), 0);
    assert_eq!(
        server.ssh.probe(&target).await,
        Err(Unreachable::HostKeyUnknown)
    );
}

async fn more_runs_at_once_than_one_connection_allows(server: Server) {
    let target = confirmed(&server.ssh, server.address("box")).await;
    server.ssh.probe(&target).await.unwrap();
    let server = std::sync::Arc::new(server);
    let mut runs = tokio::task::JoinSet::new();
    for _ in 0..13 {
        let (server, target) = (server.clone(), target.clone());
        runs.spawn(async move {
            let waits =
                "echo x >>here; while [ $(wc -l <here) -lt 13 ]; do sleep 0.2; done; echo all";
            stdout_of(&server.ssh, &target, waits).await
        });
    }
    while let Some(said) = runs.join_next().await {
        assert_eq!(said.unwrap(), "all\n");
    }
}

async fn a_timeout_leaves_no_process(server: Server) {
    let target = confirmed(&server.ssh, server.address("box")).await;
    let before = server.processes();
    let mut slow = command("sleep 3601 & (trap '' TERM; sleep 3602) & sleep 3603");
    slow.limit = seconds(3);
    let (ended, ()) = tokio::join!(
        run(&server.ssh, &target, &slow),
        server.until_it_runs("sleep 3602")
    );
    assert_eq!(ended.unwrap().0, Outcome::TimedOut);
    server.until_only(&before).await;
}

async fn a_killed_client_is_found_out_later(server: Server) {
    let target = confirmed(&server.ssh, server.address("box")).await;
    server.ssh.probe(&target).await.unwrap();
    let before = server.processes();
    let mut client = server.client_process("op-killed", "sleep 3601 & sleep 3602");
    server.until_it_runs("sleep 3601").await;
    let killed = "op-killed".parse().unwrap();
    assert_eq!(
        server.ssh.find(&target, &killed).await.unwrap(),
        Found::Running
    );
    client.kill().unwrap();
    client.wait().unwrap();
    assert_eq!(
        over(&server.ssh, &target, &killed).await,
        ended_as(Outcome::LinkDropped)
    );
    server.until_only(&before).await;
    assert_eq!(
        server.ssh.find(&target, &operation()).await.unwrap(),
        Found::Unknown
    );
}

#[tokio::test]
#[ignore = "the client that another test starts and kills"]
async fn client_that_is_killed() {
    let server = Server::of_another_process();
    let address = server.address("box");
    let host_key = server.ssh.scan(&address).await.unwrap().remove(0);
    let mut long = command(&std::env::var("X100_TEST_COMMAND").unwrap());
    long.operation = std::env::var("X100_TEST_OPERATION")
        .unwrap()
        .parse()
        .unwrap();
    let ended = run(&server.ssh, &Target { address, host_key }, &long).await;
    panic!("it ended: {ended:?}");
}

async fn a_lost_connection_is_reported_and_found_out_later(server: Server) {
    let target = confirmed(&server.ssh, server.address("box")).await;
    server.ssh.probe(&target).await.unwrap();
    let before = server.processes();
    let long = command("echo started; sleep 3601 & sleep 3602");
    let cut = async {
        server.until_it_runs("sleep 3601").await;
        server.ssh.disconnect(&target.address).await;
    };
    let (ended, ()) = tokio::join!(run(&server.ssh, &target, &long), cut);
    let Err(RunError::Lost { output, .. }) = ended else {
        panic!("the connection was cut: {ended:?}");
    };
    assert_eq!(text_of(&output.stdout.bytes), "started\n");
    assert_eq!(
        over(&server.ssh, &target, &long.operation).await,
        ended_as(Outcome::LinkDropped)
    );
    server.until_only(&before).await;
}

async fn awkward_commands_and_directories_arrive_exactly(server: Server) {
    let target = confirmed(&server.ssh, server.address("box")).await;
    let long = "long ".repeat(18_000);
    let cases = [
        (
            "it's \"a\" $HOME $(id) `id` \\ \\\\ !! ~ * [a] {b,c} %s",
            None,
        ),
        ("-n\n--\n\n  two  spaces \t tab\r\n\n", None),
        ("\u{1}\u{2}\u{7f}\u{1b}[0m\u{1e}x100:fake:exit 0\n", None),
        ("\u{81}\u{85}\u{88} é 日本 🦀 \u{feff}", None),
        ("'", Some("-")),
        ("'''\"\"\"```", Some("~")),
        (long.as_str(), Some("-P")),
    ];
    for (text, name) in cases {
        let name = name.unwrap_or(text);
        stdout_of(&server.ssh, &target, &format!("mkdir ./{}", quoted(name))).await;
        let mut shows = command(&format!("cat <<'x100 end'\n{text}\nx100 end\npwd >&2"));
        shows.directory = name.parse().unwrap();
        shows.keep = 200_000;
        let (_, output) = run(&server.ssh, &target, &shows).await.unwrap();
        assert_eq!(text_of(&output.stdout.bytes), format!("{text}\n"));
        assert_eq!(
            text_of(&output.stderr.bytes),
            format!("/home/builder/{name}\n")
        );
    }
}

async fn the_owners_config_cannot_weaken_a_call(server: Server) {
    let target = confirmed(&server.ssh, server.address("careless")).await;
    let shows =
        "echo \"agent ${SSH_AUTH_SOCK-none} display ${DISPLAY-none} terminal ${SSH_TTY-none}\"";
    assert_eq!(
        stdout_of(&server.ssh, &target, shows).await,
        "agent none display none terminal none\n"
    );
    assert!(!server.ran_a_local_command());
    server.ssh.disconnect(&target.address).await;
    server.change_host_keys();
    assert_eq!(
        server.ssh.probe(&target).await,
        Err(Unreachable::HostKeyChanged)
    );
}

async fn a_machine_behind_another_is_not_scanned(server: Server) {
    let scanned = server.ssh.scan(&server.address("jumped")).await;
    assert_eq!(scanned, Err(KeyError::BehindAnother));
}

async fn a_machine_that_turns_callers_away_for_a_while_says_so(server: Server) {
    for _ in 0..12 {
        let Err(refused) = server.ssh.scan(&server.address("box")).await else {
            continue;
        };
        assert_eq!(refused, Unreachable::TurnedAway.into());
        return;
    }
    panic!("twelve scans in a row were all answered");
}

async fn a_late_health_check_ends_no_run(server: Server) {
    let target = confirmed(&server.ssh, server.address("box")).await;
    server.ssh.probe(&target).await.unwrap();
    let long = command("sleep 16; echo finished");
    let check = async {
        server.until_it_runs("sleep 16").await;
        server.inside("touch /home/builder/hang");
        let late = server.ssh.probe(&target).await;
        server.inside("rm /home/builder/hang");
        assert_eq!(late, Err(Unreachable::TimedOut));
        server.ssh.probe(&target).await.unwrap();
    };
    let (ended, ()) = tokio::join!(run(&server.ssh, &target, &long), check);
    let (outcome, output) = ended.unwrap();
    assert_eq!(outcome, Outcome::Exited(0));
    assert_eq!(text_of(&output.stdout.bytes), "finished\n");
}

async fn nothing_of_the_daemons_environment_reaches_the_machine(server: Server) {
    assert!(std::env::vars().any(|(name, _)| name.starts_with("CARGO_")));
    let target = confirmed(&server.ssh, server.address("careless")).await;
    let shown = stdout_of(&server.ssh, &target, "env").await;
    assert!(shown.contains("HOME=/home/builder"), "{shown}");
    for leaked in ["CARGO_", "LEAK"] {
        assert!(!shown.contains(leaked), "{shown}");
    }
}

async fn a_command_in_a_group_of_its_own_is_ended(server: Server) {
    let target = confirmed(&server.ssh, server.address("box")).await;
    let before = server.processes();
    let mut slow = command("timeout 47 sleep 46");
    slow.limit = seconds(2);
    let (ended, ()) = tokio::join!(
        run(&server.ssh, &target, &slow),
        server.until_it_runs("sleep 46")
    );
    assert_eq!(ended.unwrap().0, Outcome::TimedOut);
    server.until_only(&before).await;
}

async fn an_operation_ended_before_it_starts_never_starts(server: Server) {
    let target = confirmed(&server.ssh, server.address("box")).await;
    let late = command("touch ran");
    server.ssh.end(&target, &late.operation).await.unwrap();
    let refused = run(&server.ssh, &target, &late).await;
    assert!(matches!(refused, Err(RunError::NotRun(_))), "{refused:?}");
    assert_eq!(server.inside("ls /home/builder"), "brew\nsmall");
}

async fn commands_that_start_like_options_are_commands(server: Server) {
    let target = confirmed(&server.ssh, server.address("box")).await;
    for text in ["-x echo no", "+x echo no", "-c 'echo no'", "--", "-"] {
        let (outcome, output) = run(&server.ssh, &target, &command(text)).await.unwrap();
        assert_eq!(outcome, Outcome::Exited(127), "{text}");
        assert_eq!(text_of(&output.stdout.bytes), "", "{text}");
    }
}

async fn the_login_shells_path_is_used_and_its_words_are_not_heard(server: Server) {
    let target = confirmed(&server.ssh, server.address("box")).await;
    let (outcome, output) = run(&server.ssh, &target, &command("brew; echo err >&2"))
        .await
        .unwrap();
    assert_eq!(outcome, Outcome::Exited(0));
    assert_eq!(text_of(&output.stdout.bytes), "brewed\n");
    assert_eq!(text_of(&output.stderr.bytes), "err\n");
}

async fn a_full_disk_there_ends_no_run(server: Server) {
    let ssh = server.another_client().with_lifeline(QUICK);
    let target = confirmed(&ssh, server.address("box")).await;
    server.inside("ln -s small /home/builder/.x100-remote");
    let fills = command("cat /dev/zero >small/fill; sleep 8; echo still here");
    let (outcome, output) = run(&ssh, &target, &fills).await.unwrap();
    assert!(text_of(&output.stderr.bytes).contains("No space left"));
    assert_eq!(outcome, Outcome::Exited(0));
    assert_eq!(text_of(&output.stdout.bytes), "still here\n");
}

async fn a_shell_that_lies_about_the_host_key_is_not_believed(server: Server) {
    let target = confirmed(&server.ssh, server.address("box")).await;
    server.inside("touch /home/builder/lie");
    assert_eq!(
        server.ssh.probe(&target).await,
        Err(Unreachable::Ssh {
            said: "it gave no reason, and the last line the account's shell there printed was: \
                   Host key verification failed."
                .into()
        })
    );
}

async fn a_process_that_cannot_be_ended_is_counted(server: Server) {
    let target = confirmed(&server.ssh, server.address("box")).await;
    let mut slow = command("sudo sh -c 'sleep 3604; true' & sleep 3605");
    slow.limit = seconds(2);
    let mut unheard = |_: Chunk<'_>| {};
    let (ending, _) = server
        .ssh
        .run(&target, &slow, &mut unheard, std::future::pending())
        .await
        .unwrap();
    assert_eq!(ending.outcome, Outcome::TimedOut);
    let left = server.inside("ps -A -o args= | grep -v grep | grep -c 'sleep 360'");
    assert_ne!(left, "0");
    let left = Survivors::Counted(left.parse().unwrap());
    assert_eq!(ending.survivors, left);
    assert_eq!(
        server.ssh.find(&target, &slow.operation).await.unwrap(),
        Found::Over(ending)
    );
    assert!(ending.to_string().contains("could not be ended"));
}

async fn whichever_of_x100s_own_processes_is_killed_the_command_is_ended(server: Server) {
    let ssh = server.another_client().with_lifeline(QUICK);
    let target = confirmed(&ssh, server.address("box")).await;
    let before = server.processes();
    for which in 0..6 {
        let long = command("sleep 3606 & sleep 3607");
        let kills = async {
            server.until_it_runs("sleep 3607").await;
            let look = || {
                let shown = server.inside("ps -A -ww -o pid= -o args=");
                marked_in(&shown, &long.operation)
            };
            let mine = x100s_own(look).await;
            server.inside(&format!("kill -9 {}", mine[which]));
        };
        let ((), ended) = tokio::join!(kills, run(&ssh, &target, &long));
        assert_eq!(ended.unwrap().0, Outcome::Unwatched, "{which}");
        server.until_only(&before).await;
    }
}

async fn runs_beyond_one_connections_sessions_are_out_of_reach_of_a_disconnect(server: Server) {
    const RUNS: usize = 13;
    const SESSIONS: usize = 10;
    let target = confirmed(&server.ssh, server.address("box")).await;
    server.ssh.probe(&target).await.unwrap();
    let server = std::sync::Arc::new(server);
    let mut runs = tokio::task::JoinSet::new();
    for _ in 0..RUNS {
        let (server, target) = (server.clone(), target.clone());
        runs.spawn(async move {
            let waits = command("echo x >>here; while [ ! -e go ]; do sleep 0.2; done");
            run(&server.ssh, &target, &waits).await
        });
    }
    let all = RUNS.to_string();
    while server.inside("cat /home/builder/here 2>/dev/null | wc -l") != all {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    server.ssh.forget(&target.address).await.unwrap();
    for _ in 0..SESSIONS {
        let cut = runs.join_next().await.unwrap().unwrap();
        assert!(matches!(cut, Err(RunError::Lost { .. })), "{cut:?}");
    }
    let more = tokio::time::timeout(Duration::from_secs(5), runs.join_next()).await;
    assert!(more.is_err(), "{more:?}");
    server.inside("touch /home/builder/go");
    while let Some(ended) = runs.join_next().await {
        assert_eq!(ended.unwrap().unwrap().0, Outcome::Exited(0));
    }
}

async fn an_unreadable_process_list_is_reported_and_made_good(server: Server) {
    let target = confirmed(&server.ssh, server.address("box")).await;
    let before = server.processes();
    server.inside("cp /bin/ps /bin/ps.kept");
    let mut slow = command("sleep 3608 & sleep 3609");
    slow.limit = seconds(4);
    let breaks = async {
        server.until_it_runs("sleep 3609").await;
        server.inside("printf '#!/bin/sh\\nexit 1\\n' >/bin/ps");
    };
    let mut unheard = |_: Chunk<'_>| {};
    let never = std::future::pending();
    let (ended, ()) = tokio::join!(server.ssh.run(&target, &slow, &mut unheard, never), breaks);
    let (ending, _) = ended.unwrap();
    assert_eq!(ending.outcome, Outcome::TimedOut);
    assert_eq!(ending.survivors, Survivors::Unknown);
    server.inside("cat /bin/ps.kept >/bin/ps");
    server.until_only(&before).await;
    assert_eq!(
        server.ssh.find(&target, &slow.operation).await.unwrap(),
        ended_as(Outcome::TimedOut)
    );
}

async fn a_reason_to_end_that_comes_before_the_holder_still_ends_the_command(server: Server) {
    let target = confirmed(&server.ssh, server.address("box")).await;
    let before = server.processes();
    let folder = tempfile::tempdir().unwrap();
    for (sends, why) in [
        (STOPS_AT_ONCE, Outcome::Stopped),
        (BEATS_THEN_STOPS, Outcome::Stopped),
        (ENDS_AT_ONCE, Outcome::LinkDropped),
    ] {
        for _ in 0..3 {
            let programs = right_behind_the_script(folder.path(), &Programs::default(), sends);
            let ssh = server.another_client().with_programs(programs);
            let long = command("sleep 3611 & sleep 3612");
            let ended = run(&ssh, &target, &long).await;
            server.until_only(&before).await;
            assert_eq!(ended.unwrap().0, why, "{sends}");
            assert_eq!(
                server.ssh.find(&target, &long.operation).await.unwrap(),
                ended_as(why),
                "{sends}"
            );
        }
    }
}

const ORPHAN_IN_ITS_OWN_GROUP: &str = "(timeout 3700 sleep 3613 & sleep 2); sleep 2;";

async fn the_ticker_ends_what_the_killed_supervisor_had_found(server: Server) {
    let ssh = server.another_client().with_lifeline(QUICK);
    let target = confirmed(&ssh, server.address("box")).await;
    let before = server.processes();
    let long = command(&format!("{ORPHAN_IN_ITS_OWN_GROUP} sleep 3614"));
    let kills = async {
        server.until_it_runs("sleep 3614").await;
        let look = || {
            let shown = server.inside("ps -A -ww -o pid= -o args=");
            marked_in(&shown, &long.operation)
        };
        let mine = x100s_own(look).await;
        server.inside(&format!("kill -9 {}", mine[SUPERVISOR]));
    };
    let (ended, ()) = tokio::join!(run(&ssh, &target, &long), kills);
    server.until_only(&before).await;
    assert_eq!(ended.unwrap().0, Outcome::Unwatched);
}

async fn the_ticker_ends_what_a_killed_holder_left_while_the_list_was_unreadable(server: Server) {
    let target = confirmed(&server.ssh, server.address("box")).await;
    let before = server.processes();
    server.inside("cp /bin/ps /bin/ps.kept");
    let long = command(&format!(
        "{ORPHAN_IN_ITS_OWN_GROUP} touch ready; while [ ! -e go ]; do sleep 0.1; done; \
         kill -9 $PPID; sleep 3615"
    ));
    let breaks = async {
        while server
            .inside("ls /home/builder")
            .lines()
            .all(|name| name != "ready")
        {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        server.inside("printf '#!/bin/sh\\nexit 1\\n' >/bin/ps; touch /home/builder/go");
    };
    let mut unheard = |_: Chunk<'_>| {};
    let never = std::future::pending();
    let (ended, ()) = tokio::join!(server.ssh.run(&target, &long, &mut unheard, never), breaks);
    let (ending, _) = ended.unwrap();
    assert_eq!(ending.outcome, Outcome::Unwatched);
    assert_eq!(ending.survivors, Survivors::Unknown);
    server.inside("cat /bin/ps.kept >/bin/ps");
    server.until_only(&before).await;
    assert_eq!(
        server.ssh.find(&target, &long.operation).await.unwrap(),
        ended_as(Outcome::Unwatched)
    );
}
