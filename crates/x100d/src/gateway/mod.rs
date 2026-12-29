pub(crate) mod auth;
pub(crate) mod identity;
pub(crate) mod image;
pub(crate) mod pairing;
pub(crate) mod scope;
mod throttle;

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio::sync::{oneshot, watch};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::Instant;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use x100_core::id::{ComputerId, DeviceId};
use x100_core::settings::GatewaySettings;
use x100_core::time::Timestamp;

use crate::hub::Hub;
use crate::{computers, conn};
use identity::Identity;
use pairing::Pairing;
use throttle::Throttle;

pub(crate) type Socket = WebSocketStream<TlsStream<TcpStream>>;

const MOST_UNSIGNED: usize = 16;

const MOST_SESSIONS: usize = 64;

const AUTH_WITHIN: Duration = Duration::from_secs(10);

const BIND_AGAIN: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(crate) struct Gateway {
    pub(crate) changing: tokio::sync::Mutex<()>,
    listener: Mutex<Option<Listener>>,
    status: Mutex<Status>,
    sessions: Mutex<Sessions>,
    pairing: Mutex<Pairing>,
    identity: Mutex<Option<Arc<Identity>>>,
    throttle: Mutex<Throttle>,
    connections: Mutex<JoinSet<()>>,
}

struct Listener {
    at: (Option<String>, u16),
    task: JoinHandle<()>,
}

#[derive(Default, Clone)]
pub(crate) struct Status {
    pub(crate) bound: Option<SocketAddr>,
    pub(crate) problem: Option<String>,
    pub(crate) fingerprint: Option<String>,
}

#[derive(Default)]
struct Sessions {
    next: u64,
    open: HashMap<u64, Entry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Guest {
    Phone(DeviceId),
    Computer(ComputerId),
}

struct Entry {
    guest: Option<Guest>,
    kill: watch::Sender<bool>,
}

pub(crate) struct Session {
    hub: Arc<Hub>,
    id: u64,
    host: IpAddr,
    pub(crate) certificate: [u8; 32],
}

impl Session {
    pub(crate) fn sign_in(&self, guest: Guest) {
        if let Some(entry) = self.hub.gateway.sessions().open.get_mut(&self.id) {
            entry.guest = Some(guest);
        }
    }

    pub(crate) fn failed(&self) {
        let now = self.hub.clock.now();
        self.hub.gateway.throttle().failed(self.host, now);
    }

    pub(crate) fn succeeded(&self) {
        self.hub.gateway.throttle().succeeded(self.host);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.hub.gateway.sessions().open.remove(&self.id);
    }
}

impl Gateway {
    fn sessions(&self) -> MutexGuard<'_, Sessions> {
        self.sessions.lock().expect("sessions lock")
    }

    fn throttle(&self) -> MutexGuard<'_, Throttle> {
        self.throttle.lock().expect("throttle lock")
    }

    pub(crate) fn pairing(&self) -> MutexGuard<'_, Pairing> {
        self.pairing.lock().expect("pairing lock")
    }

    pub(crate) fn status(&self) -> Status {
        self.status.lock().expect("status lock").clone()
    }

    fn set_status(&self, status: Status) {
        *self.status.lock().expect("status lock") = status;
    }

    pub(crate) fn connected(&self) -> Vec<DeviceId> {
        self.sessions()
            .open
            .values()
            .filter_map(|e| match e.guest {
                Some(Guest::Phone(device)) => Some(device),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn end_sessions(&self, guest: Guest) {
        self.close(|entry| entry.guest == Some(guest));
    }

    pub(crate) fn identity(&self) -> Option<Arc<Identity>> {
        self.identity.lock().expect("identity lock").clone()
    }

    fn set_identity(&self, identity: Option<Arc<Identity>>) {
        *self.identity.lock().expect("identity lock") = identity;
    }

    fn expire(&self, id: u64) {
        if let Some(entry) = self.sessions().open.get(&id)
            && entry.guest.is_none()
        {
            let _ = entry.kill.send(true);
        }
    }

    fn close(&self, which: impl Fn(&Entry) -> bool) {
        for entry in self.sessions().open.values().filter(|e| which(e)) {
            let _ = entry.kill.send(true);
        }
    }

    fn admit(&self, host: IpAddr, now: Timestamp) -> Option<(u64, watch::Receiver<bool>)> {
        if self.throttle().blocked(host, now) {
            return None;
        }
        let mut sessions = self.sessions();
        let unsigned = sessions.open.values().filter(|e| e.guest.is_none()).count();
        if unsigned >= MOST_UNSIGNED || sessions.open.len() >= MOST_SESSIONS {
            return None;
        }
        sessions.next += 1;
        let id = sessions.next;
        let (kill, killed) = watch::channel(false);
        sessions.open.insert(id, Entry { guest: None, kill });
        Some((id, killed))
    }
}

pub(crate) fn address(text: &str) -> Result<Ipv4Addr, String> {
    let address: Ipv4Addr = text
        .parse()
        .map_err(|_| format!("`{text}` is not an IPv4 address"))?;
    if address.is_unspecified() || address.is_multicast() || address.is_broadcast() {
        return Err(format!(
            "`{text}` is not one address of this machine: give the one the phone is to dial"
        ));
    }
    Ok(address)
}

pub(crate) fn settings(hub: &Hub) -> GatewaySettings {
    hub.log
        .with_state(|s| s.settings().gateway.clone())
        .unwrap_or_default()
}

pub(crate) fn reached_at(hub: &Hub) -> Option<(String, String)> {
    let status = hub.gateway.status();
    let bound = status.bound?;
    let host = settings(hub)
        .advertise
        .unwrap_or_else(|| bound.ip().to_string());
    Some((
        format!("wss://{host}:{}", bound.port()),
        status.fingerprint?,
    ))
}

pub(crate) async fn apply(hub: &Arc<Hub>) {
    let wanted = settings(hub);
    let at = (wanted.address.clone(), wanted.port);
    let running = hub
        .gateway
        .listener
        .lock()
        .expect("listener lock")
        .as_ref()
        .is_some_and(|l| l.at == at);
    if wanted.enabled && running {
        return;
    }
    close_listener(hub).await;
    if !wanted.enabled {
        return;
    }
    let (tried, first) = oneshot::channel();
    let task = tokio::spawn(listen(Arc::clone(hub), wanted, tried));
    *hub.gateway.listener.lock().expect("listener lock") = Some(Listener { at, task });
    let _ = first.await;
}

async fn close_listener(hub: &Hub) {
    let listener = hub.gateway.listener.lock().expect("listener lock").take();
    if let Some(listener) = listener {
        listener.task.abort();
        let _ = listener.task.await;
    }
    hub.gateway.close(|_| true);
    hub.gateway.pairing().clear();
    hub.gateway.set_identity(None);
    hub.computers.stop();
    hub.gateway.set_status(Status::default());
}

pub(crate) async fn stop(hub: &Hub) {
    hub.computers.stop();
    let listener = hub.gateway.listener.lock().expect("listener lock").take();
    if let Some(listener) = listener {
        listener.task.abort();
        let _ = listener.task.await;
    }
    let mut connections = std::mem::take(&mut *hub.gateway.connections.lock().expect("lock"));
    let _ = tokio::time::timeout(Duration::from_secs(3), async {
        while connections.join_next().await.is_some() {}
    })
    .await;
    connections.shutdown().await;
}

fn open(hub: &Hub, wanted: &GatewaySettings) -> Result<(TcpListener, Arc<Identity>), String> {
    let text = wanted
        .address
        .as_deref()
        .ok_or("no address to listen on is set")?;
    let at = SocketAddr::from((address(text)?, wanted.port));
    let identity = identity::load_or_create(&hub.config.data_dir.join("gateway"))?;
    let failed = |e: std::io::Error| format!("cannot listen on {at}: {e}");
    let socket = TcpSocket::new_v4().map_err(failed)?;
    socket.set_reuseaddr(true).map_err(failed)?;
    socket.bind(at).map_err(failed)?;
    Ok((socket.listen(128).map_err(failed)?, Arc::new(identity)))
}

async fn listen(hub: Arc<Hub>, wanted: GatewaySettings, tried: oneshot::Sender<()>) {
    let mut tried = Some(tried);
    let (listener, identity) = loop {
        let opened = open(&hub, &wanted);
        let status = match &opened {
            Ok((listener, identity)) => Status {
                bound: listener.local_addr().ok(),
                problem: None,
                fingerprint: Some(identity::fingerprint(&identity.certificate)),
            },
            Err(problem) => {
                if tried.is_some() {
                    eprintln!("x100d: the gateway is not listening: {problem}");
                }
                Status {
                    problem: Some(problem.clone()),
                    ..Status::default()
                }
            }
        };
        hub.gateway.set_status(status);
        if let Ok((_, identity)) = &opened {
            hub.gateway.set_identity(Some(Arc::clone(identity)));
            computers::apply(&hub);
        }
        if let Some(tried) = tried.take() {
            let _ = tried.send(());
        }
        match opened {
            Ok(opened) => break opened,
            Err(_) => tokio::time::sleep(BIND_AGAIN).await,
        }
    };
    let tls = TlsAcceptor::from(Arc::clone(&identity.tls));
    loop {
        match listener.accept().await {
            Ok((stream, peer)) => {
                accept(&hub, stream, peer.ip(), identity.certificate, tls.clone())
            }
            Err(e) => {
                eprintln!("x100d: the gateway could not accept a connection: {e}");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
}

fn accept(
    hub: &Arc<Hub>,
    stream: TcpStream,
    host: IpAddr,
    certificate: [u8; 32],
    tls: TlsAcceptor,
) {
    let Some((id, killed)) = hub.gateway.admit(host, hub.clock.now()) else {
        return;
    };
    let session = Session {
        hub: Arc::clone(hub),
        id,
        host,
        certificate,
    };
    let mut connections = hub.gateway.connections.lock().expect("lock");
    while connections.try_join_next().is_some() {}
    connections.spawn(connection(Arc::clone(hub), stream, tls, session, killed));
}

async fn connection(
    hub: Arc<Hub>,
    stream: TcpStream,
    tls: TlsAcceptor,
    session: Session,
    mut killed: watch::Receiver<bool>,
) {
    let deadline = Instant::now() + AUTH_WITHIN;
    let shutdown = hub.stopping();
    let id = session.id;
    let socket = tokio::select! {
        socket = tokio::time::timeout_at(deadline, upgrade(stream, tls)) => socket,
        _ = killed.wait_for(|k| *k) => return,
    };
    let Ok(Ok(socket)) = socket else {
        return;
    };
    let mut expiry = JoinSet::new();
    let expiring = Arc::clone(&hub);
    expiry.spawn(async move {
        tokio::time::sleep_until(deadline).await;
        expiring.gateway.expire(id);
    });
    let killed = async move {
        if killed.wait_for(|k| *k).await.is_err() {
            std::future::pending::<()>().await;
        }
    };
    conn::serve_phone(hub, socket, session, killed, shutdown).await;
}

#[allow(clippy::result_large_err)]
fn refuse_browsers(request: &Request, response: Response) -> Result<Response, ErrorResponse> {
    if request.headers().contains_key("origin") {
        let mut refused = ErrorResponse::new(Some("a browser may not connect".into()));
        *refused.status_mut() = StatusCode::FORBIDDEN;
        return Err(refused);
    }
    Ok(response)
}

async fn upgrade(stream: TcpStream, tls: TlsAcceptor) -> Result<Socket, String> {
    let stream = tls.accept(stream).await.map_err(|e| e.to_string())?;
    let config = WebSocketConfig::default()
        .max_message_size(Some(conn::PHONE_MAX_INBOUND))
        .max_frame_size(Some(conn::PHONE_MAX_INBOUND));
    tokio_tungstenite::accept_hdr_async_with_config(stream, refuse_browsers, Some(config))
        .await
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blocked_address_is_not_admitted_and_another_is() {
        let gateway = Gateway::default();
        let now = Timestamp::from_millis(1000);
        let stranger = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2));
        for _ in 0..5 {
            assert!(gateway.admit(stranger, now).is_some());
            gateway.throttle().failed(stranger, now);
        }
        assert!(gateway.admit(stranger, now).is_none());
        assert!(
            gateway
                .admit(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 3)), now)
                .is_some()
        );
        let later = now + Duration::from_secs(60);
        assert!(gateway.admit(stranger, later).is_some());
    }
}
