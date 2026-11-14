//! A port inside a sandbox made reachable from the host: a listener on the host's loopback whose
//! every connection the tunnel carries to that port on the sandbox's own loopback.
//!
//! The listener is bound to 127.0.0.1 and nothing else, so only the builder's own machine can
//! reach it. It belongs to the process it serves (see [`crate::processes`]) and closes when that
//! process ends, is stopped, or goes with its sandbox.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;

use tokio::net::TcpListener;
use tokio::task::{JoinHandle, JoinSet};

use crate::tunnel;
use crate::{Error, io};

/// The listener and the connections it accepted. Dropping it closes them all.
pub(crate) struct Exposure(JoinHandle<()>);

impl Drop for Exposure {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Listens on a free port of the host's loopback for `port` inside.
pub(crate) async fn open(
    tunnel: Arc<tunnel::Host>,
    port: u16,
) -> Result<(SocketAddr, Exposure), Error> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .map_err(io("listening on the host's loopback"))?;
    let addr = listener
        .local_addr()
        .map_err(io("reading the listener's address"))?;
    let task = tokio::spawn(async move {
        // Held here so aborting this task ends every connection with the listener.
        let mut connections = JoinSet::new();
        loop {
            tokio::select! {
                accepted = listener.accept() => match accepted {
                    Ok((socket, _)) => {
                        let tunnel = Arc::clone(&tunnel);
                        connections.spawn(async move { tunnel.dial(port, socket).await });
                    }
                    // Out of descriptors, most likely: the next accept may succeed.
                    Err(_) => tokio::time::sleep(std::time::Duration::from_millis(50)).await,
                },
                Some(_) = connections.join_next(), if !connections.is_empty() => {}
            }
        }
    });
    Ok((addr, Exposure(task)))
}
