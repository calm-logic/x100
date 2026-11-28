//! How a client and a daemon learn whether they can talk. The wire carries no promise between
//! builds, so they must be the same build: `hello` carries the client's protocol version and build
//! id, and the daemon answers with its own in `welcome`, or refuses with `unsupported_protocol`
//! whose data is its welcome. Each side reads only `protocol` and `build` from the other's message
//! before anything else, so a build whose hello or welcome is shaped otherwise is still told
//! apart. Every build keeps those two fields.

use std::fmt;

use serde_json::Value;

use crate::error::{ErrorCode, RpcError};
use crate::types::Welcome;

/// The version of the handshake itself: the shape of `hello` and `welcome`. A test fails when
/// either changes shape until this is raised.
pub const PROTOCOL_VERSION: u32 = 3;

/// This build's id: a hash of the sources that decide what crosses the wire (see `build_id.rs`).
/// A client and a daemon talk only when theirs are the same.
pub const BUILD: &str = env!("X100_BUILD");

/// x100's version, set once for the whole workspace in the root `Cargo.toml`. Two builds of one
/// version may still differ, so a client and a daemon compare [`BUILD`], never this.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// One side of a connection, as its hello or welcome describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Side {
    pub protocol: u32,
    /// `None` for a build of protocol 1, which had no build id.
    pub build: Option<String>,
}

impl Side {
    pub fn this() -> Side {
        Side {
            protocol: PROTOCOL_VERSION,
            build: Some(BUILD.into()),
        }
    }

    /// Reads a hello's params or a welcome from any build, whatever else it holds.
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

/// A client and a daemon from different builds. Its text is what the client tells the builder.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub struct Mismatch {
    pub client: Side,
    pub daemon: Side,
    /// The daemon's process, where it said, so the builder can stop it.
    pub daemon_pid: Option<u32>,
    /// Why an outdated daemon stayed running instead of shutting down automatically.
    pub busy: Option<String>,
}

impl Mismatch {
    /// The mismatch a client finds in the daemon's welcome, or in the data of its refusal.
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

/// The daemon's welcome, also the data of its refusal.
pub fn welcome() -> Welcome {
    Welcome {
        protocol: PROTOCOL_VERSION,
        build: BUILD.into(),
        pid: std::process::id(),
        replacing: false,
        busy: None,
    }
}

/// The daemon's answer when it is shutting down to let the caller start a newer build.
pub fn welcome_replacing() -> Welcome {
    Welcome {
        replacing: true,
        ..welcome()
    }
}

/// The daemon's reading of a hello's params, before they are read as this build's [`Hello`],
/// which another build's may not fit: a hello from another build is refused with this build's
/// welcome as the error's data, so the client can say which builds differ. Called by the daemon
/// only, so this process is the daemon.
///
/// [`Hello`]: crate::Hello
pub fn check_hello(params: &Value) -> Result<(), RpcError> {
    check_hello_with(params, false, None)
}

/// Like [`check_hello`], annotating the refusal welcome with whether this daemon is shutting down
/// to be replaced (`replacing`) or why it stayed running (`busy`).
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
