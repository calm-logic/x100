use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc;
use x100_core::harness::Support;
use x100_core::run::Failure;
use x100_core::time::{FakeClock, Timestamp};

use super::{Launch, launch};
use crate::handle::{ConnectionHandle, InputError};
use crate::harness::{Permissions, StallPolicy};
use crate::output::ConnectionOutput;
use crate::protocol::{Effects, Input, Protocol, Ready};
use crate::wire::{Incoming, Wire};

#[derive(Default)]
struct Echo {
    holds: bool,
    background: bool,
    silence: Duration,
}

impl Protocol for Echo {
    fn begin(&mut self, fx: &mut Effects) {
        fx.started = Some(Ok(Ready {
            version: "1".into(),
            warnings: Vec::new(),
            session: None,
        }));
    }

    fn line(&mut self, line: &str, fx: &mut Effects) {
        self.holds = line == "a call";
        self.background = line == "in the background" || line == "asleep for an hour";
        if line == "asleep for an hour" {
            self.silence = Duration::from_secs(3_600);
        }
        fx.emit(ConnectionOutput::Text(line.to_owned()));
    }

    fn input(&mut self, _: Input, _: &mut Effects) -> Result<(), InputError> {
        Ok(())
    }

    fn settled(&self) -> bool {
        !self.holds
    }

    fn waits_in_background(&self) -> bool {
        self.background
    }

    fn expected_silence(&self) -> Duration {
        self.silence
    }

    fn closing(&mut self, fx: &mut Effects) {
        fx.emit(ConnectionOutput::Text("closing".into()));
    }
}

async fn echo() -> (ConnectionHandle, mpsc::UnboundedSender<Incoming>) {
    let minute = Duration::from_secs(60);
    let stall = StallPolicy {
        silent: minute,
        while_tool_runs: minute,
        check_every: minute,
    };
    echo_with(stall, Arc::new(FakeClock::new(Timestamp::from_millis(1)))).await
}

async fn echo_with(
    stall: StallPolicy,
    clock: Arc<FakeClock>,
) -> (ConnectionHandle, mpsc::UnboundedSender<Incoming>) {
    let wire = Wire::new();
    let lines = wire.tx.clone();
    let launched = Launch {
        support: Support::default(),
        stall,
        permissions: Permissions::AllowAll,
        clock,
        daemon_call: None,
        cleanup: None,
    };
    let handle = launch(launched, Box::<Echo>::default(), wire)
        .await
        .unwrap();
    (handle, lines)
}

fn read(handle: &mut ConnectionHandle) -> Vec<ConnectionOutput> {
    std::iter::from_fn(|| handle.try_next()).collect()
}

fn text(words: &str) -> ConnectionOutput {
    ConnectionOutput::Text(words.to_owned())
}

#[tokio::test]
async fn the_last_words_come_after_every_line_that_was_already_read() {
    let (mut handle, lines) = echo().await;
    let mut want = Vec::new();
    for n in 0..50 {
        let line = format!("Line {n}.");
        want.push(text(&line));
        lines.send(Incoming::Line(line)).unwrap();
    }
    handle.control().last_words().await;
    want.push(text("closing"));
    assert_eq!(read(&mut handle), want);
}

#[tokio::test]
async fn the_last_words_are_read_before_they_are_acknowledged_when_the_process_has_exited() {
    for _ in 0..20 {
        let (mut handle, lines) = echo().await;
        lines.send(Incoming::Line("Line.".into())).unwrap();
        lines.send(Incoming::Exited { code: Some(0) }).unwrap();
        lines.send(Incoming::Closed { broken: false }).unwrap();
        handle.control().last_words().await;
        let out = read(&mut handle);
        assert!(
            out.starts_with(&[text("Line."), text("closing")]),
            "{out:?}"
        );
        let exited = ConnectionOutput::Failed(Failure::ProcessExited { code: Some(0) });
        let ending = [text("closing"), exited];
        assert!(out[2..].iter().all(|o| ending.contains(o)), "{out:?}");
    }
}

#[tokio::test]
async fn a_connection_settles_once_every_call_it_holds_back_is_shown() {
    let (mut handle, lines) = echo().await;
    let control = handle.control();
    lines.send(Incoming::Line("a call".into())).unwrap();
    let settled = control.settled();
    tokio::pin!(settled);
    let early = tokio::time::timeout(Duration::from_millis(50), &mut settled).await;
    assert!(early.is_err(), "it still holds a call back");
    lines.send(Incoming::Line("its error".into())).unwrap();
    settled.await;
    assert_eq!(read(&mut handle), [text("a call"), text("its error")]);
}

#[tokio::test]
async fn a_turn_waiting_on_work_in_the_background_has_the_time_a_running_tool_has() {
    let minute = Duration::from_secs(60);
    let stall = StallPolicy {
        silent: minute,
        while_tool_runs: 30 * minute,
        check_every: Duration::from_millis(10),
    };
    let clock = Arc::new(FakeClock::new(Timestamp::from_millis(1)));
    let (mut handle, lines) = echo_with(stall, Arc::clone(&clock)).await;
    handle.turn("go").await.unwrap();
    lines
        .send(Incoming::Line("in the background".into()))
        .unwrap();
    assert_eq!(handle.next().await, Some(text("in the background")));
    clock.advance(2 * minute);
    tokio::time::sleep(Duration::from_millis(100)).await;
    clock.advance(30 * minute);
    assert_eq!(handle.next().await, Some(text("closing")));
    let out = handle.next().await;
    let Some(ConnectionOutput::Failed(Failure::Stalled { silent_for })) = out else {
        panic!("the turn stalls once the longer limit passes: {out:?}");
    };
    assert_eq!(silent_for, 32 * minute);
}

#[tokio::test]
async fn a_turn_that_said_how_long_it_will_be_silent_is_not_stalled_before_then() {
    let minute = Duration::from_secs(60);
    let stall = StallPolicy {
        silent: minute,
        while_tool_runs: 30 * minute,
        check_every: Duration::from_millis(10),
    };
    let clock = Arc::new(FakeClock::new(Timestamp::from_millis(1)));
    let (mut handle, lines) = echo_with(stall, Arc::clone(&clock)).await;
    handle.turn("go").await.unwrap();
    let asleep = "asleep for an hour";
    lines.send(Incoming::Line(asleep.into())).unwrap();
    assert_eq!(handle.next().await, Some(text(asleep)));
    clock.advance(59 * minute);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(read(&mut handle), []);
    clock.advance(2 * minute);
    assert_eq!(handle.next().await, Some(text("closing")));
    let out = handle.next().await;
    let Some(ConnectionOutput::Failed(Failure::Stalled { silent_for })) = out else {
        panic!("the turn stalls once the time it named has passed: {out:?}");
    };
    assert_eq!(silent_for, 61 * minute);
}
