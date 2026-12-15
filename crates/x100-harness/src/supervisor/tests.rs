use std::sync::Arc;
use std::time::Duration;

use x100_core::harness::Support;
use x100_core::time::{FakeClock, Timestamp};

use super::{Launch, launch};
use crate::handle::InputError;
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

#[tokio::test]
async fn the_last_words_come_after_every_line_that_was_already_read() {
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
    let mut handle = launch(launched, Box::new(Echo), wire).await.unwrap();
    let mut want: Vec<String> = (0..50).map(|n| format!("Line {n}.")).collect();
    for line in &want {
        lines.send(Incoming::Line(line.clone())).unwrap();
    }
    handle.control().last_words().await;
    want.push("closing".into());
    let mut read = Vec::new();
    while let Some(out) = handle.try_next() {
        match out {
            ConnectionOutput::Text(text) => read.push(text),
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(read, want);
}
