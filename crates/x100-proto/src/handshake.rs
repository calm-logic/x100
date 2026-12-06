use std::fmt;

use serde_json::Value;

use crate::error::{ErrorCode, RpcError};
use crate::types::Welcome;

pub const PROTOCOL_VERSION: u32 = 3;

pub const BUILD: &str = env!("X100_BUILD");

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Side {
    pub protocol: u32,
    pub build: Option<String>,
}

impl Side {
    pub fn this() -> Side {
        Side {
            protocol: PROTOCOL_VERSION,
            build: Some(BUILD.into()),
        }
    }

    pub fn read(message: &Value) -> Side {
        Side {
            protocol: message["protocol"]
                .as_u64()
                .and_then(|p| u32::try_from(p).ok())
                .unwrap_or(0),
            build: message["build"].as_str().map(str::to_owned),
        }
    }
}

impl fmt::Display for Side {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.build {
            Some(b) => write!(f, "build {b}"),
            None => write!(
                f,
                "a build of protocol {}, from before builds were compared",
                self.protocol
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub struct Mismatch {
    pub client: Side,
    pub daemon: Side,
    pub daemon_pid: Option<u32>,
    pub busy: Option<String>,
}

impl Mismatch {
    pub fn of_daemon(welcome: &Value) -> Option<Mismatch> {
        let daemon = Side::read(welcome);
        (daemon != Side::this()).then(|| Mismatch {
            client: Side::this(),
            daemon,
            daemon_pid: welcome["pid"].as_u64().and_then(|p| u32::try_from(p).ok()),
            busy: welcome["busy"].as_str().map(str::to_owned),
        })
    }
}

impl fmt::Display for Mismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let stop = match self.daemon_pid {
            Some(pid) => format!("stop the daemon (kill {pid})"),
            None => "stop the daemon (x100d)".into(),
        };
        let restart = "start x100 again, which starts the daemon built with it";
        let what = match self.daemon.protocol.cmp(&self.client.protocol) {
            std::cmp::Ordering::Less => format!("{stop} and {restart}"),
            std::cmp::Ordering::Greater => {
                format!("use the x100 built with the daemon, or {stop} and {restart}")
            }
            std::cmp::Ordering::Equal => {
                format!("{stop} and {restart}, or use the x100 built with the daemon")
            }
        };
        match &self.busy {
            Some(why) => write!(
                f,
                "this x100 is {} and the daemon is {}, and they must be the same build \
                 (the daemon was not restarted automatically because {why}): {what}",
                self.client, self.daemon
            ),
            None => write!(
                f,
                "this x100 is {} and the daemon is {}, and they must be the same build: {what}",
                self.client, self.daemon
            ),
        }
    }
}

pub fn welcome() -> Welcome {
    Welcome {
        protocol: PROTOCOL_VERSION,
        build: BUILD.into(),
        pid: std::process::id(),
        replacing: false,
        busy: None,
    }
}

pub fn welcome_replacing() -> Welcome {
    Welcome {
        replacing: true,
        ..welcome()
    }
}

pub fn check_hello(params: &Value) -> Result<(), RpcError> {
    check_hello_with(params, false, None)
}

pub fn check_hello_with(
    params: &Value,
    replacing: bool,
    busy: Option<String>,
) -> Result<(), RpcError> {
    let client = Side::read(params);
    if client == Side::this() {
        return Ok(());
    }
    let daemon = Side::this();
    let mut refused = RpcError::new(
        ErrorCode::UnsupportedProtocol,
        format!(
            "this daemon is {daemon} and the client is {client}, and they must be the same build"
        ),
    );
    let data = Welcome {
        replacing,
        busy,
        ..welcome()
    };
    refused.data = Some(Box::new(
        serde_json::to_value(data).expect("a welcome serialises"),
    ));
    Err(refused)
}
