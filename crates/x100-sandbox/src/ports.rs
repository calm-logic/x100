use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, RandomState};
use std::net::{Ipv4Addr, SocketAddr, TcpStream as StdStream, UdpSocket};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{JoinHandle, JoinSet};

use crate::expose::{Exposure, Ways};
use crate::{Error, io};

pub const DAEMON_PORTS: usize = 32;
pub const AGENT_PORTS: usize = 8;

const AGENT_RANGE: (u16, u16) = (20000, 32767);
const AVOIDED: &[u16] = &[24678, 25565, 27017, 27018, 27019, 28017];

pub(crate) struct Ports {
    daemon: Vec<u16>,
    routes: Arc<Mutex<HashMap<u16, SocketAddr>>>,
    next: AtomicUsize,
    agent: Vec<u16>,
    serving: Arc<Mutex<HashSet<u16>>>,
    listeners: Vec<JoinHandle<()>>,
    _claims: Vec<UdpSocket>,
}

impl Drop for Ports {
    fn drop(&mut self) {
        for task in &self.listeners {
            task.abort();
        }
    }
}

impl Ports {
    pub(crate) async fn open(daemon: usize, agent: usize) -> Result<Ports, Error> {
        let routes: Arc<Mutex<HashMap<u16, SocketAddr>>> = Arc::default();
        let mut ports = Ports {
            daemon: Vec::new(),
            routes: Arc::clone(&routes),
            next: AtomicUsize::new(0),
            agent: Vec::new(),
            serving: Arc::default(),
            listeners: Vec::new(),
            _claims: Vec::new(),
        };
        for _ in 0..daemon {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
                .await
                .map_err(io("holding a port for the sandbox on the host's loopback"))?;
            let port = listener
                .local_addr()
                .map_err(io("reading a held port"))?
                .port();
            ports.daemon.push(port);
            ports
                .listeners
                .push(tokio::spawn(hold(listener, port, Arc::clone(&routes))));
        }
        let given = give(agent)?;
        ports.agent = given.iter().map(|(port, _)| *port).collect();
        ports._claims = given.into_iter().map(|(_, claim)| claim).collect();
        Ok(ports)
    }

    pub(crate) fn daemon(&self) -> &[u16] {
        &self.daemon
    }

    pub(crate) fn agent(&self) -> &[u16] {
        &self.agent
    }
}

async fn hold(listener: TcpListener, port: u16, routes: Arc<Mutex<HashMap<u16, SocketAddr>>>) {
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((socket, _)) => {
                    let to = routes.lock().expect("ports lock").get(&port).copied();
                    if let Some(to) = to {
                        connections.spawn(pipe(socket, to));
                    }
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            },
            Some(_) = connections.join_next(), if !connections.is_empty() => {}
        }
    }
}

async fn pipe(mut inside: TcpStream, to: SocketAddr) {
    if let Ok(mut host) = TcpStream::connect(to).await {
        let _ = inside.set_nodelay(true);
        let _ = host.set_nodelay(true);
        let _ = tokio::io::copy_bidirectional(&mut inside, &mut host).await;
    }
}

fn answers(port: u16) -> bool {
    StdStream::connect_timeout(
        &SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        Duration::from_millis(200),
    )
    .is_ok()
}

fn claim(port: u16) -> Option<UdpSocket> {
    if AVOIDED.contains(&port) {
        return None;
    }
    let claim = UdpSocket::bind((Ipv4Addr::LOCALHOST, port)).ok()?;
    let bindable = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok();
    (bindable && !answers(port)).then_some(claim)
}

fn give(n: usize) -> Result<Vec<(u16, UdpSocket)>, Error> {
    let (first, last) = AGENT_RANGE;
    let span = usize::from(last - first) + 1;
    let start = usize::try_from(RandomState::new().hash_one(std::process::id()) % span as u64)
        .unwrap_or_default();
    let mut chosen = Vec::new();
    for step in 0..span {
        if chosen.len() == n {
            break;
        }
        let Ok(offset) = u16::try_from((start + step) % span) else {
            continue;
        };
        let port = first + offset;
        if let Some(claim) = claim(port) {
            chosen.push((port, claim));
        }
    }
    if chosen.len() < n {
        return Err(Error::Spec(format!(
            "only {} of the {n} ports a sandbox may serve on are free between {first} and {last}",
            chosen.len()
        )));
    }
    Ok(chosen)
}

struct Serving {
    port: u16,
    serving: Arc<Mutex<HashSet<u16>>>,
}

impl Drop for Serving {
    fn drop(&mut self) {
        self.serving.lock().expect("ports lock").remove(&self.port);
    }
}

#[async_trait]
impl Ways for Ports {
    async fn forward(&self, to: SocketAddr) -> Result<SocketAddr, Error> {
        if !to.ip().is_loopback() {
            return Err(Error::Spec(format!("{to} is not a loopback address")));
        }
        let mut routes = self.routes.lock().expect("ports lock");
        let n = self.daemon.len();
        let start = self.next.load(Ordering::Relaxed);
        let found = (0..n)
            .map(|i| (start + i) % n)
            .find(|&i| !routes.contains_key(&self.daemon[i]));
        let Some(i) = found else {
            return Err(Error::Spec(format!(
                "all {n} of the sandbox's ports for the daemon's addresses are taken, so {to} \
                 cannot be reached from inside. A sandbox's rules never widen: end a process \
                 or a connection of this sandbox to free one"
            )));
        };
        self.next.store((i + 1) % n, Ordering::Relaxed);
        let port = self.daemon[i];
        routes.insert(port, to);
        Ok(SocketAddr::from((Ipv4Addr::LOCALHOST, port)))
    }

    fn unforward(&self, inside: SocketAddr) {
        self.routes
            .lock()
            .expect("ports lock")
            .remove(&inside.port());
    }

    async fn expose(&self, _asked: u16) -> Result<(u16, SocketAddr, Exposure), Error> {
        let mut serving = self.serving.lock().expect("ports lock");
        let port = self
            .agent
            .iter()
            .copied()
            .find(|p| !serving.contains(p) && !answers(*p));
        let Some(port) = port else {
            let ports: Vec<String> = self.agent.iter().map(u16::to_string).collect();
            return Err(Error::Spec(format!(
                "all the ports this sandbox may serve on ({}) are in use, so nothing was started. \
                 Stop a server of this sandbox to free one",
                ports.join(", ")
            )));
        };
        serving.insert(port);
        let held = Serving {
            port,
            serving: Arc::clone(&self.serving),
        };
        Ok((
            port,
            SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
            Exposure::holding(held),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn two_sandboxes_never_share_a_port() {
        let a = Ports::open(4, 4).await.unwrap();
        let b = Ports::open(4, 4).await.unwrap();
        let all: HashSet<u16> = [a.daemon(), a.agent(), b.daemon(), b.agent()]
            .concat()
            .into_iter()
            .collect();
        assert_eq!(all.len(), 16, "{all:?}");
        for p in a.agent().iter().chain(b.agent()) {
            assert!((AGENT_RANGE.0..=AGENT_RANGE.1).contains(p), "{p}");
        }
        let given: Vec<u16> = a.agent().to_vec();
        for p in &given {
            assert!(claim(*p).is_none(), "{p} can be claimed twice");
        }
        drop(a);
        for p in &given {
            assert!(claim(*p).is_some(), "{p} is still claimed");
        }
    }

    #[test]
    fn a_port_whose_claim_is_held_elsewhere_is_not_given() {
        let held = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = held.local_addr().unwrap().port();
        assert!(claim(port).is_none());
        drop(held);
    }

    #[tokio::test]
    async fn a_port_with_no_route_closes_at_once_and_a_route_reaches_its_address() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let host = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let to = host.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = host.accept().await {
                let _ = s.write_all(b"host").await;
            }
        });
        let ports = Ports::open(2, 1).await.unwrap();
        let unrouted = SocketAddr::from((Ipv4Addr::LOCALHOST, ports.daemon()[1]));
        let inside = ports.forward(to).await.unwrap();
        assert_eq!(inside.port(), ports.daemon()[0]);
        let mut got = String::new();
        let mut s = TcpStream::connect(inside).await.unwrap();
        s.read_to_string(&mut got).await.unwrap();
        assert_eq!(got, "host");
        let mut s = TcpStream::connect(unrouted).await.unwrap();
        let mut none = Vec::new();
        let read = s.read_to_end(&mut none).await;
        assert!(read.is_err() || none.is_empty(), "{none:?}");
        let second = ports.forward(to).await.unwrap();
        let full = ports.forward(to).await.unwrap_err().to_string();
        assert!(full.contains("all 2"), "{full}");
        ports.unforward(second);
        ports
            .forward(to)
            .await
            .expect("a freed port is taken again");
    }

    #[tokio::test]
    async fn a_full_set_of_serving_ports_starts_nothing() {
        let ports = Ports::open(1, 1).await.unwrap();
        let (port, at, held) = ports.expose(18080).await.unwrap();
        assert_eq!(port, ports.agent()[0]);
        assert_eq!(at, SocketAddr::from((Ipv4Addr::LOCALHOST, port)));
        let refused = ports.expose(18080).await.err().unwrap().to_string();
        assert!(refused.contains(&port.to_string()), "{refused}");
        drop(held);
        ports
            .expose(18080)
            .await
            .expect("a stopped server's port is given again");
    }
}
