use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;

use tokio::net::TcpListener;
use tokio::task::{JoinHandle, JoinSet};

use crate::tunnel;
use crate::{Error, io};

pub(crate) struct Exposure(JoinHandle<()>);

impl Drop for Exposure {
    fn drop(&mut self) {
        self.0.abort();
    }
}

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
        let mut connections = JoinSet::new();
        loop {
            tokio::select! {
                accepted = listener.accept() => match accepted {
                    Ok((socket, _)) => {
                        let tunnel = Arc::clone(&tunnel);
                        connections.spawn(async move { tunnel.dial(port, socket).await });
                    }
                    Err(_) => tokio::time::sleep(std::time::Duration::from_millis(50)).await,
                },
                Some(_) = connections.join_next(), if !connections.is_empty() => {}
            }
        }
    });
    Ok((addr, Exposure(task)))
}
