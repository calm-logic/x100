use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use x100_core::event::{DaemonEvent, Upgrade};
use x100_core::party::Actor;

use crate::hub::Hub;

const LOOK: Duration = Duration::from_secs(1);

pub(crate) async fn watch(hub: Arc<Hub>) {
    let program = loop {
        tokio::time::sleep(hub.config.upgrade_check).await;
        if let Some(program) = hub.replacement() {
            break program;
        }
    };
    record(
        &hub,
        Upgrade::Pending {
            build: x100_proto::BUILD.into(),
        },
    )
    .await;
    let noticed = hub.clock.now();
    let look = hub.config.upgrade_check.min(LOOK);
    let mut drained = None;
    loop {
        let settings = hub.log.with_state(|s| s.settings().clone());
        let now = hub.clock.now();
        match drained {
            None if now >= noticed + settings.upgrade_wait => {
                let turns = hub.orch.drain().await;
                record(
                    &hub,
                    Upgrade::Draining {
                        turns: turns as u32,
                    },
                )
                .await;
                if turns == 0 {
                    break;
                }
                drained = Some(now);
            }
            None if hub.orch.turns_in_flight().await == 0 => {
                if hub.orch.hold_turns(true).await == 0 {
                    break;
                }
                hub.orch.hold_turns(false).await;
            }
            None => {}
            Some(since) => {
                let turns = hub.orch.turns_in_flight().await;
                if turns == 0 {
                    break;
                }
                if now >= since + settings.stall_timeout {
                    eprintln!(
                        "x100d: {turns} agent turns still run past the stall timeout of the \
                         drain: they stop with this daemon and the new build takes them over"
                    );
                    break;
                }
            }
        }
        tokio::time::sleep(look).await;
    }
    hub.upgrade(program);
}

pub(crate) async fn started(hub: &Hub, from: String) {
    let to = x100_proto::BUILD.into();
    record(hub, Upgrade::Started { from, to }).await;
}

async fn record(hub: &Hub, step: Upgrade) {
    let log = hub.log.clone();
    let event = DaemonEvent::Upgrade(step);
    let appended = tokio::task::spawn_blocking(move || log.append(Actor::Daemon, event)).await;
    if let Ok(Err(e)) = appended {
        eprintln!("x100d: an upgrade's step is not in the daemon's log: {e}");
    }
}

pub fn restart_command(program: PathBuf, args: &[std::ffi::OsString]) -> std::process::Command {
    let mut kept = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--upgraded-from" {
            args.next();
            continue;
        }
        kept.push(arg.clone());
    }
    let mut command = std::process::Command::new(program);
    command
        .args(kept)
        .arg("--upgraded-from")
        .arg(x100_proto::BUILD)
        .stdin(std::process::Stdio::null());
    command
}
