use x100_core::event::ProjectEvent;
use x100_core::party::Actor;
use x100_core::process::{Process, ProcessEnd, ProcessName};

use super::{At, Plan, Refusal};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ProcessPlan {
    Start {
        name: ProcessName,
        command: String,
        port: Option<u16>,
    },
    Stop {
        name: ProcessName,
    },
}

const NAME_MAX: usize = 64;

pub(crate) fn start(
    at: &At,
    name: &ProcessName,
    command: &str,
    port: Option<u16>,
) -> Result<Plan, Refusal> {
    let ok = !name.0.is_empty()
        && name.0.len() <= NAME_MAX
        && !name.0.starts_with('.')
        && name
            .0
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if !ok {
        return Err(format!(
            "a process's name is 1 to {NAME_MAX} letters, digits, `-`, `_` or `.`, not starting \
             with `.`"
        ));
    }
    if command.trim().is_empty() {
        return Err("the command is empty".into());
    }
    if port == Some(0) {
        return Err("`port` is the port your server listens on in your sandbox, 1 to 65535".into());
    }
    if at.me.processes.contains_key(name) {
        return Err(format!(
            "a process named `{}` is already running: stop it first or choose another name",
            name.0
        ));
    }
    let process = Process {
        agent: at.id(),
        name: name.clone(),
        command: command.to_owned(),
    };
    Ok(Plan {
        events: vec![(Actor::Agent(at.id()), ProjectEvent::ProcessStarted(process))],
        process: Some(ProcessPlan::Start {
            name: name.clone(),
            command: command.to_owned(),
            port,
        }),
        ..Plan::default()
    })
}

pub(crate) fn stop(at: &At, name: &ProcessName) -> Result<Plan, Refusal> {
    if !at.me.processes.contains_key(name) {
        return Ok(Plan {
            reply: Some(
                serde_json::json!({
                    "process": name.0,
                    "stopped": false,
                    "note": format!(
                        "No process named `{}` is running for you: there is nothing to stop.",
                        name.0
                    ),
                })
                .to_string(),
            ),
            ..Plan::default()
        });
    }
    let stopped = ProjectEvent::ProcessStopped {
        agent: at.id(),
        name: name.clone(),
        end: ProcessEnd::Stopped,
    };
    Ok(Plan {
        events: vec![(Actor::Agent(at.id()), stopped)],
        process: Some(ProcessPlan::Stop { name: name.clone() }),
        ..Plan::default()
    })
}
