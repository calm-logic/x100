use std::any::Any;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio::net::TcpListener;
use tokio::process::Child;
use tokio::task::{JoinHandle, JoinSet};

use crate::tunnel;
use crate::{Error, io};

#[async_trait]
pub(crate) trait Ways: Send + Sync {
    async fn forward(&self, to: SocketAddr) -> Result<SocketAddr, Error>;
    fn unforward(&self, inside: SocketAddr);
    async fn expose(&self, port: u16) -> Result<(u16, SocketAddr, Exposure), Error>;
}

pub(crate) struct Exposure {
    _held: Box<dyn Any + Send + Sync>,
}

impl Exposure {
    pub(crate) fn holding(held: impl Any + Send + Sync) -> Self {
        Self {
            _held: Box::new(held),
        }
    }
}

pub(crate) struct Aborting(pub(crate) JoinHandle<()>);

impl Drop for Aborting {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct Tunnelled(Arc<tunnel::Host>);

pub(crate) async fn tunnelled(anchor: &mut Child, wait: Duration) -> Result<Arc<dyn Ways>, Error> {
    let (Some(to), Some(from)) = (anchor.stdin.take(), anchor.stdout.take()) else {
        return Err(Error::Spec("the anchor has no pipes".into()));
    };
    let tunnel = tunnel::Host::start(from, to, wait)
        .await
        .map_err(io("starting the sandbox"))?;
    Ok(Arc::new(Tunnelled(Arc::new(tunnel))))
}

#[async_trait]
impl Ways for Tunnelled {
    async fn forward(&self, to: SocketAddr) -> Result<SocketAddr, Error> {
        self.0
            .forward(to)
            .await
            .map_err(io(format!("mapping {to} into the sandbox")))?;
        Ok(to)
    }

    fn unforward(&self, inside: SocketAddr) {
        self.0.unforward(inside);
    }

    async fn expose(&self, port: u16) -> Result<(u16, SocketAddr, Exposure), Error> {
        let (addr, exposure) = open(Arc::clone(&self.0), port).await?;
        Ok((port, addr, exposure))
    }
}

async fn open(tunnel: Arc<tunnel::Host>, port: u16) -> Result<(SocketAddr, Exposure), Error> {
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
                    Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
                },
                Some(_) = connections.join_next(), if !connections.is_empty() => {}
            }
        }
    });
    Ok((addr, Exposure::holding(Aborting(task))))
}
