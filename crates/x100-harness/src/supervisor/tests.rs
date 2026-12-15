use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc;
use x100_core::harness::Support;
use x100_core::time::{FakeClock, Timestamp};

use super::{Launch, launch};
use crate::handle::{ConnectionHandle, InputError};
use crate::harness::{Permissions, StallPolicy};
use crate::output::ConnectionOutput;
use crate::protocol::{Effects, Input, Protocol, Ready};
use crate::wire::{Incoming, Wire};

struct Echo;

impl Protocol for Echo {
    fn begin(&mut self, fx: &mut Effects) {
        fx.started = Some(Ok(Ready {
            version: "1".into(),
            warnings: Vec::new(),
            session: None,
        }));
    }

    fn line(&mut self, line: &str, fx: &mut Effects) {
        fx.emit(ConnectionOutput::Text(line.to_owned()));
    }

    fn input(&mut self, _: Input, _: &mut Effects) -> Result<(), InputError> {
        Ok(())
    }

    fn closing(&mut self, fx: &mut Effects) {
        fx.emit(ConnectionOutput::Text("closing".into()));
    }
}

async fn echo() -> (ConnectionHandle, mpsc::UnboundedSender<Incoming>) {
    let wire = Wire::new();
    let lines = wire.tx.clone();
    let minute = Duration::from_secs(60);
    let launched = Launch {
        support: Support::default(),
        stall: StallPolicy {
            silent: minute,
            while_tool_runs: minute,
            check_every: minute,
        },
        permissions: Permissions::AllowAll,
        clock: Arc::new(FakeClock::new(Timestamp::from_millis(1))),
        daemon_call: None,
        cleanup: None,
    };
    let handle = launch(launched, Box::new(Echo), wire).await.unwrap();
    (handle, lines)
}

fn texts(handle: &mut ConnectionHandle) -> Vec<String> {
    std::iter::from_fn(|| handle.try_next())
        .filter_map(|out| match out {
            ConnectionOutput::Text(text) => Some(text),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn the_last_words_come_after_every_line_that_was_already_read() {
    let (mut handle, lines) = echo().await;
    let mut want: Vec<String> = (0..50).map(|n| format!("Line {n}.")).collect();
    for line in &want {
        lines.send(Incoming::Line(line.clone())).unwrap();
    }
    handle.control().last_words().await;
    want.push("closing".into());
    assert_eq!(texts(&mut handle), want);
}

#[tokio::test]
async fn the_last_words_are_read_before_they_are_acknowledged_when_the_process_has_exited() {
    for _ in 0..20 {
        let (mut handle, lines) = echo().await;
        lines.send(Incoming::Line("Line.".into())).unwrap();
        lines.send(Incoming::Exited { code: Some(0) }).unwrap();
        lines.send(Incoming::Closed { broken: false }).unwrap();
        handle.control().last_words().await;
        let read = texts(&mut handle);
        let first: Vec<&str> = read.iter().take(2).map(String::as_str).collect();
        assert_eq!(first, ["Line.", "closing"]);
    }
}
