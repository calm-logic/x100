//! Moving onto a new build of the daemon installed over its program, between agent turns.
//!
//! The daemon looks at its program on disk every `upgrade_check`. Once it was replaced, it starts
//! again on the new one at the first moment no agent turn runs in any project: connected clients
//! connect again by themselves, and a warm driver is ended as at any stop, its agent's next turn
//! on a new driver. To be sure no turn starts in the moment it decides, it holds every project's
//! turns while it asks how many run, and lets them go again if any does.
//!
//! If no such moment comes within the `upgrade_wait` setting, it drains: no new turn starts, a
//! held `wait` ends its turn, and it starts again once the running turns end. A turn that runs on
//! past the stall timeout after that is stopped with the daemon and taken over by the new build,
//! as after any restart.
//!
//! The daemon itself stops as on SIGTERM. The program then starts the new one in its place,
//! which waits for the old one to let go of the data directory and records both builds.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use x100_core::event::{DaemonEvent, Upgrade};
use x100_core::party::Actor;

use crate::hub::Hub;

/// How often a pending upgrade looks for a moment with no turn running.
const LOOK: Duration = Duration::from_secs(1);

/// Runs until the daemon's program is replaced and a moment comes to move onto it, then stops the
/// daemon to start again on it.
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
            // Looked at first without holding anything, so a busy daemon holds no turn back.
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

/// The new build's first line, once it serves.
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

/// The program to start in this daemon's place, with the arguments it was started with, and the
/// build it comes from in place of any it was started with.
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
