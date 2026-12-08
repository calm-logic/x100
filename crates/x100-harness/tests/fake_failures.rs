mod common;

use std::time::Duration;

use common::fake::*;
use common::*;
use x100_core::capacity::UsageWindow;
use x100_core::harness::ProviderFailure;
use x100_core::money::Percent;
use x100_core::run::Failure;
use x100_core::time::Clock;
use x100_harness::{ConnectionOutput, Harness, InputError, group_is_empty};

#[tokio::test]
async fn a_fake_told_to_crash_is_reported_failed_with_the_reason() {
    let s = setup(
        r#"[[turn]]
steps = [{ text = "about to crash" }, { crash = 3 }]"#,
    );
    let mut handle = s.harness.start(spec_in(&s.work)).await.unwrap();
    let pid = handle.info().pid;
    handle.turn("go").await.unwrap();
    let seen = until_end(&mut handle).await;
    assert_eq!(
        seen[..2],
        [
            ConnectionOutput::InputConfirmed("go".into()),
            ConnectionOutput::Text("about to crash".into())
        ]
    );
    assert_eq!(
        seen.last(),
        Some(&ConnectionOutput::Failed(Failure::ProcessExited {
            code: Some(3)
        }))
    );
    assert_eq!(next(&mut handle).await, None);
    assert!(group_is_empty(pid));
}

#[tokio::test]
async fn a_fake_whose_turn_crashes_or_stalls_first_never_accepts_its_prompt() {
    for first in ["{ crash = 3 }", "{ stall = true }", "{ fail = \"run\" }"] {
        let s = setup(&format!("[[turn]]\nsteps = [{first}]"));
        let mut handle = s.harness.start(spec_in(&s.work)).await.unwrap();
        let control = handle.control();
        handle.turn("go").await.unwrap();
        if first.contains("stall") {
            s.clock.advance(Duration::from_secs(5 * 60 + 1));
            assert!(control.check_stall().await);
        }
        let seen = until_end(&mut handle).await;
        assert!(
            seen.iter().all(|o| !o.accepts_prompt()),
            "{first}: {seen:?}"
        );
        assert!(
            matches!(seen.last(), Some(ConnectionOutput::Failed(_))),
            "{first}: {seen:?}"
        );
    }
}

#[tokio::test]
async fn a_fake_told_to_stall_fails_once_the_timeout_passes_on_the_fake_clock_and_not_before() {
    let s = setup(
        r#"[[turn]]
steps = [{ text = "working" }, { stall = true }]"#,
    );
    let mut handle = s.harness.start(spec_in(&s.work)).await.unwrap();
    let control = handle.control();
    handle.turn("go").await.unwrap();
    assert_eq!(
        next(&mut handle).await,
        Some(ConnectionOutput::InputConfirmed("go".into()))
    );
    assert_eq!(
        next(&mut handle).await,
        Some(ConnectionOutput::Text("working".into()))
    );

    s.clock.advance(Duration::from_secs(5 * 60));
    assert!(
        !control.check_stall().await,
        "silent for exactly the timeout is not past it"
    );
    s.clock.advance(Duration::from_millis(1));
    assert!(control.check_stall().await);
    assert_eq!(
        next(&mut handle).await,
        Some(ConnectionOutput::Failed(Failure::Stalled {
            silent_for: Duration::from_millis(5 * 60 * 1000 + 1)
        }))
    );
    assert_eq!(next(&mut handle).await, None);
}

#[tokio::test]
async fn the_stall_timeout_is_longer_while_a_tool_runs_and_does_not_run_between_turns() {
    let s = setup(
        r#"[[turn]]
steps = [{ text = "idle next" }]
[[turn]]
steps = [{ run = "sleep 600" }]"#,
    );
    let mut handle = s.harness.start(spec_in(&s.work)).await.unwrap();
    let control = handle.control();
    handle.turn("one").await.unwrap();
    until_end(&mut handle).await;
    s.clock.advance(Duration::from_secs(24 * 3600));
    assert!(!control.check_stall().await);

    handle.turn("two").await.unwrap();
    let (_, call) = until(&mut handle, |o| {
        matches!(o, ConnectionOutput::ToolCall { .. })
    })
    .await;
    assert!(matches!(call, ConnectionOutput::ToolCall { name, .. } if name == "run"));
    s.clock.advance(Duration::from_secs(29 * 60));
    assert!(
        !control.check_stall().await,
        "a running command has thirty minutes"
    );
    s.clock
        .advance(Duration::from_secs(60) + Duration::from_millis(1));
    assert!(control.check_stall().await);
    assert!(matches!(
        next(&mut handle).await,
        Some(ConnectionOutput::Failed(Failure::Stalled { .. }))
    ));
}

#[tokio::test]
async fn a_provider_error_in_the_script_is_reported_as_that_provider_failure() {
    let cases = [
        (
            "rate_limited",
            Some(ProviderFailure::RateLimited { retry_after: None }),
        ),
        ("key_refused", Some(ProviderFailure::KeyRefused)),
        (
            "usage_limit",
            Some(ProviderFailure::UsageLimit {
                said: "boom".into(),
                resets_at: None,
                backoff: None,
            }),
        ),
        (
            "outage",
            Some(ProviderFailure::Outage {
                detail: "boom".into(),
            }),
        ),
        ("run", None),
    ];
    for (kind, provider) in cases {
        let s = setup(&format!(
            "[[turn]]\nsteps = [{{ fail = \"{kind}\", detail = \"boom\" }}]"
        ));
        let mut handle = s.harness.start(spec_in(&s.work)).await.unwrap();
        handle.turn("go").await.unwrap();
        assert_eq!(
            until_end(&mut handle).await,
            [ConnectionOutput::Failed(Failure::Error {
                detail: "boom".into(),
                provider
            })]
        );
    }
}

#[tokio::test]
async fn usage_windows_in_the_script_reset_counting_from_the_connections_clock() {
    let s = setup(
        r#"[[turn]]
steps = [{ windows = [{ name = "5-hour", used = 96, resets_in_secs = 600 }, { name = "7-day", used = 30 }] }]"#,
    );
    let mut handle = s.harness.start(spec_in(&s.work)).await.unwrap();
    handle.turn("go").await.unwrap();
    let ends = until_end(&mut handle).await;
    let reported = ends.iter().find_map(|o| match o {
        ConnectionOutput::Usage(w) => Some(w.clone()),
        _ => None,
    });
    let now = s.clock.now();
    assert_eq!(
        reported,
        Some(vec![
            UsageWindow {
                name: "5-hour".into(),
                used: Percent::new(96).unwrap(),
                resets_at: Some(now + Duration::from_secs(600)),
                models: None,
            },
            UsageWindow {
                name: "7-day".into(),
                used: Percent::new(30).unwrap(),
                resets_at: None,
                models: None,
            },
        ])
    );
}

#[tokio::test]
async fn stopping_a_connection_stops_its_child_and_everything_in_its_process_group() {
    let s = setup(
        r#"[[turn]]
steps = [{ run = "echo $$ > pid.txt; exec sleep 300" }]"#,
    );
    let mut handle = s.harness.start(spec_in(&s.work)).await.unwrap();
    let pgid = handle.info().pid;
    handle.turn("go").await.unwrap();
    until(&mut handle, |o| {
        matches!(o, ConnectionOutput::ToolCall { .. })
    })
    .await;
    let pid_file = s.work.join("pid.txt");
    eventually("the command to start", || read_pid(&pid_file).is_some()).await;
    let sleeper = read_pid(&pid_file).unwrap();
    assert!(process_alive(sleeper));

    handle.stop().await;
    let rest = until_end(&mut handle).await;
    assert!(
        rest.iter()
            .all(|o| !matches!(o, ConnectionOutput::Failed(_))),
        "{rest:?}"
    );
    eventually("the process group to empty", || group_is_empty(pgid)).await;
    eventually("the command to die", || !process_alive(sleeper)).await;
    assert_eq!(handle.turn("more").await, Err(InputError::Ended));
}

#[tokio::test]
async fn a_program_gone_from_where_it_was_found_is_told_apart_though_the_line_is_wrapped() {
    let s = setup("[[turn]]\nsteps = [{ text = \"hi\" }]");
    let gone = s._dir.path().join("fake-harness");
    std::fs::copy(FAKE, &gone).unwrap();
    let harness = x100_harness::fake::FakeHarness::new(
        &gone,
        s._dir.path().join("script.toml"),
        std::sync::Arc::new(s.clock.clone()),
        None,
    )
    .unwrap();
    std::fs::remove_file(&gone).unwrap();
    let mut spec = spec_in(&s.work);
    spec.wrap = x100_harness::CommandWrapper::new(|line| x100_harness::CommandLine {
        program: "/bin/sh".into(),
        args: vec![
            "-c".into(),
            "exec \"$0\"".into(),
            line.program.into_os_string(),
        ],
    });
    match harness.start(spec).await {
        Err(x100_harness::StartError::Spawn(e)) => {
            assert_eq!(e.kind(), std::io::ErrorKind::NotFound, "{e}")
        }
        Err(other) => panic!("not told apart: {other}"),
        Ok(_) => panic!("started a program that is gone"),
    }
}
