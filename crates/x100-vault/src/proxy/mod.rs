mod body;
mod call;
mod environment;
mod forward;
mod own_machine;
mod private;
pub(crate) mod tls;

use std::collections::{BTreeSet, HashMap};
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::{Arc, OnceLock, RwLock};

use async_trait::async_trait;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use x100_core::action::{GitService, Request as Action};
use x100_core::credential::{CredentialUse, UseOutcome, Via};
use x100_core::environment::http::canonical_host;
use x100_core::id::{ActionId, CredentialRef};

use crate::scope::Requester;
use crate::{Vault, VaultError};
pub use call::{CallMethod, Called, DaemonCall, Scheme};
pub use environment::EnvironmentCall;
pub use tls::{Authority, UpstreamTrust};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resolved {
    pub ip: IpAddr,
    pub port: Option<u16>,
}

impl From<IpAddr> for Resolved {
    fn from(ip: IpAddr) -> Self {
        Self { ip, port: None }
    }
}

pub struct ProxyConfig {
    pub upstream: UpstreamTrust,
    pub resolve: HashMap<String, Resolved>,
    pub closed: bool,
}

impl Default for ProxyConfig {
    fn default() -> Self {
        Self {
            upstream: UpstreamTrust::System,
            resolve: HashMap::new(),
            closed: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Admit {
    Go {
        action: ActionId,
    },
    Refuse {
        action: Option<ActionId>,
        why: String,
    },
}

#[async_trait]
pub trait Admission: Send + Sync {
    async fn admit(
        &self,
        requester: Requester,
        method: &str,
        host: &str,
        path: &str,
        git: Option<GitService>,
        private: &[IpAddr],
    ) -> Admit;

    async fn asks_about(&self, requester: Requester, host: &str, private: &[IpAddr]) -> bool;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EgressReport {
    pub requester: Requester,
    pub method: String,
    pub host: String,
    pub port: u16,
    pub path: String,
    pub git: Option<GitService>,
    pub action: Option<ActionId>,
    pub private: Vec<IpAddr>,
    pub uses: Vec<(CredentialRef, UseOutcome)>,
    pub outcome: EgressOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EgressOutcome {
    Answered(u16),
    HostRefused,
    NotAdmitted,
    Dropped,
    Tunnelled,
    NotSent(String),
    Failed(String),
}

impl EgressReport {
    pub fn credential_uses(&self) -> Vec<CredentialUse> {
        self.uses
            .iter()
            .map(|(credential, outcome)| CredentialUse {
                credential: *credential,
                agent: self.requester.agent,
                lease: Some(self.requester.lease),
                via: Via::Proxy {
                    host: self.host.clone(),
                },
                outcome: outcome.clone(),
            })
            .collect()
    }

    pub fn request(&self) -> Action {
        Action::Egress {
            lease: self.requester.lease,
            host: self.host.clone(),
            method: self.method.clone(),
            path: self.path.clone(),
            git: self.git,
            private: self.private.clone(),
        }
    }
}

pub(crate) struct Shared {
    vault: Vault,
    authority: Authority,
    client: Arc<rustls::ClientConfig>,
    resolve: HashMap<String, Resolved>,
    closed: bool,
    refused: RwLock<BTreeSet<String>>,
    daemon_loopback: RwLock<BTreeSet<u16>>,
    reports: mpsc::UnboundedSender<EgressReport>,
    admission: OnceLock<Arc<dyn Admission>>,
}

impl Shared {
    fn is_refused(&self, host: &str) -> bool {
        self.refuses(host, own_machine::is_named_by)
    }

    fn is_refused_to_the_daemon(&self, host: &str) -> bool {
        self.refuses(host, own_machine::is_loopback)
    }

    fn refuses(&self, host: &str, is_own: fn(&str) -> bool) -> bool {
        let host = canonical_host(host);
        let listed = self.refused.read().expect("refused hosts").contains(&host);
        listed || !self.resolve.contains_key(&host) && (self.closed || is_own(&host))
    }

    async fn find_elsewhere(&self, host: &str, port: u16) -> Result<Vec<SocketAddr>, String> {
        match self.resolve.get(&canonical_host(host)) {
            Some(r) => Ok(vec![SocketAddr::new(r.ip, r.port.unwrap_or(port))]),
            None => own_machine::found_elsewhere(host, port)
                .await
                .map_err(|e| format!("connecting to {host}:{port}: {e}")),
        }
    }

    async fn tcp(&self, host: &str, port: u16) -> Result<TcpStream, String> {
        match self.resolve.get(&canonical_host(host)) {
            Some(r) => TcpStream::connect((r.ip, r.port.unwrap_or(port))).await,
            None => TcpStream::connect((host, port)).await,
        }
        .map_err(|e| format!("connecting to {host}:{port}: {e}"))
    }
}

#[derive(Clone)]
pub struct Proxy {
    shared: Arc<Shared>,
}

impl Proxy {
    pub fn new(
        vault: Vault,
        authority: Authority,
        config: ProxyConfig,
    ) -> Result<(Self, mpsc::UnboundedReceiver<EgressReport>), VaultError> {
        let (reports, receiver) = mpsc::unbounded_channel();
        let client = tls::client_config(&config.upstream)?;
        let shared = Shared {
            vault,
            authority,
            client,
            resolve: config
                .resolve
                .into_iter()
                .map(|(h, ip)| (canonical_host(&h), ip))
                .collect(),
            closed: config.closed,
            refused: RwLock::new(BTreeSet::new()),
            daemon_loopback: RwLock::new(BTreeSet::new()),
            reports,
            admission: OnceLock::new(),
        };
        Ok((
            Self {
                shared: Arc::new(shared),
            },
            receiver,
        ))
    }

    pub fn authority(&self) -> &Authority {
        &self.shared.authority
    }

    pub fn admit_with(&self, admission: Arc<dyn Admission>) {
        let _ = self.shared.admission.set(admission);
    }

    pub async fn open_route(
        &self,
        requester: Requester,
        pass_through: &[&str],
        provider: &[&str],
    ) -> io::Result<Route> {
        self.open_route_dropping(requester, pass_through, provider, &[])
            .await
    }

    pub async fn open_route_dropping(
        &self,
        requester: Requester,
        pass_through: &[&str],
        provider: &[&str],
        drops: &[(&str, &str, &str)],
    ) -> io::Result<Route> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let addr = listener.local_addr()?;
        let mut token = [0u8; 16];
        crate::seal::random(&mut token).map_err(io::Error::other)?;
        let token = crate::seal::hex(&token);
        let (close, closed) = watch::channel(());
        let ctx = Arc::new(forward::RouteCtx {
            shared: Arc::clone(&self.shared),
            requester,
            token: token.clone(),
            pass_through: pass_through
                .iter()
                .map(|h| h.to_ascii_lowercase())
                .collect(),
            provider: provider.iter().map(|h| h.to_ascii_lowercase()).collect(),
            drops: drops
                .iter()
                .map(|(m, h, p)| {
                    (
                        m.to_ascii_uppercase(),
                        h.to_ascii_lowercase(),
                        (*p).to_owned(),
                    )
                })
                .collect(),
            closed,
        });
        let task = tokio::spawn(forward::accept(listener, ctx));
        Ok(Route {
            addr,
            token,
            task,
            _close: close,
        })
    }

    pub fn refuse_host(&self, host: &str) {
        self.shared
            .refused
            .write()
            .expect("refused hosts")
            .insert(canonical_host(host));
    }

    pub fn allow_host(&self, host: &str) {
        self.shared
            .refused
            .write()
            .expect("refused hosts")
            .remove(&canonical_host(host));
    }
}

pub struct Route {
    addr: SocketAddr,
    token: String,
    task: JoinHandle<()>,
    _close: watch::Sender<()>,
}

impl Route {
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn url(&self) -> String {
        self.url_at(self.addr)
    }

    pub fn url_at(&self, addr: SocketAddr) -> String {
        format!("http://x100:{}@{addr}", self.token)
    }
}

impl Drop for Route {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub fn sandbox_env(proxy_url: &str, authority: &Path, no_proxy: &[&str]) -> Vec<(String, String)> {
    let cert = authority.display().to_string();
    let mut env = Vec::new();
    for name in [
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
        "ALL_PROXY",
        "all_proxy",
    ] {
        env.push((name.to_owned(), proxy_url.to_owned()));
    }
    let no_proxy = no_proxy.join(",");
    env.push(("NO_PROXY".to_owned(), no_proxy.clone()));
    env.push(("no_proxy".to_owned(), no_proxy));
    for name in [
        "NODE_EXTRA_CA_CERTS",
        "CODEX_CA_CERTIFICATE",
        "SSL_CERT_FILE",
        "CURL_CA_BUNDLE",
        "REQUESTS_CA_BUNDLE",
        "GIT_SSL_CAINFO",
    ] {
        env.push((name.to_owned(), cert.clone()));
    }
    env
}
