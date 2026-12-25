use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http::header::{self, HeaderMap, HeaderName, HeaderValue};
use http::{Method, Request};
use http_body_util::{BodyExt, Full, Limited};
use hyper_util::rt::TokioIo;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_rustls::TlsConnector;
use x100_core::credential::UseOutcome;
use x100_core::id::CredentialRef;

use super::{EnvironmentCall, Proxy, Shared};
use crate::refs::{self, Decide};
use crate::store::Denied;

const MAX_ANSWER: usize = 4 << 20;

pub use x100_core::environment::http::HttpMethod as CallMethod;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    Https,
    Http,
}

#[derive(Clone)]
pub struct DaemonCall {
    pub method: CallMethod,
    pub scheme: Scheme,
    pub host: String,
    pub port: Option<u16>,
    pub path: String,
    pub credential: Option<CredentialRef>,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub timeout: Duration,
    pub environment: Option<EnvironmentCall>,
}

impl DaemonCall {
    pub(crate) fn effective_port(&self) -> u16 {
        self.port.unwrap_or(match self.scheme {
            Scheme::Https => 443,
            Scheme::Http => 80,
        })
    }

    pub fn authority(&self) -> String {
        let default = match self.scheme {
            Scheme::Https => 443,
            Scheme::Http => 80,
        };
        match self.port {
            Some(p) if p != default => format!("{}:{p}", self.host),
            _ => self.host.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Called {
    pub used: Option<UseOutcome>,
    pub answer: Result<(u16, Vec<u8>), String>,
    pub attempted: bool,
    pub(super) credential_refused: bool,
    pub output: Option<x100_core::environment::http::HttpOutput>,
}

impl Called {
    pub fn environment_credential_use(
        &self,
        reference: Option<CredentialRef>,
    ) -> x100_core::environment::http::HttpCredentialUse {
        use x100_core::environment::http::HttpCredentialUse;
        match (&self.used, reference) {
            (Some(UseOutcome::Injected), _) => HttpCredentialUse::Injected,
            (_, Some(_)) if self.credential_refused => HttpCredentialUse::Refused,
            (_, Some(_)) if self.attempted => HttpCredentialUse::Unknown,
            (_, Some(_)) => HttpCredentialUse::NotAttempted,
            (_, None) => HttpCredentialUse::None,
        }
    }
}

impl Proxy {
    pub async fn call(&self, mut call: DaemonCall) -> Called {
        if let Some(scope) = call.environment.take() {
            call.host = super::canonical_host(&call.host);
            return self.call_environment(call, scope).await;
        }
        let shared = &self.shared;
        let refused = |why: String| Called {
            used: None,
            attempted: false,
            credential_refused: false,
            output: None,
            answer: Err(why),
        };
        let plain_to = match call.scheme {
            Scheme::Https if shared.is_refused_to_the_daemon(&call.host) => {
                return refused(format!("the proxy refuses {}", call.host));
            }
            Scheme::Https => None,
            Scheme::Http => match self.opened(&call) {
                Some(ip) => Some(ip),
                None => {
                    return refused(format!(
                        "plain HTTP goes only to a loopback port opened for the daemon, and {} is not one",
                        call.authority()
                    ));
                }
            },
        };
        let mut swap = Swap {
            shared: Arc::clone(shared),
            credential: call.credential,
            host: call.authority(),
            used: None,
        };
        let request = request(&call, Some(&mut swap));
        let used = swap.used.take();
        drop(swap);
        let answer = match request {
            Ok(request) => {
                let sent = async {
                    match plain_to {
                        Some(ip) => {
                            let port = call.port.unwrap_or(80);
                            let tcp = tokio::net::TcpStream::connect((ip, port))
                                .await
                                .map_err(|e| format!("connecting to {}: {e}", call.authority()))?;
                            exchange(tcp, &call.host, request).await
                        }
                        None => send_tls(shared, &call, request).await,
                    }
                };
                match tokio::time::timeout(call.timeout, sent).await {
                    Ok(answer) => answer,
                    Err(_) => Err(format!(
                        "{} did not answer within {} seconds",
                        call.host,
                        call.timeout.as_secs()
                    )),
                }
            }
            Err(e) => Err(e),
        };
        let redactor = shared.vault.redactor();
        Called {
            output: None,
            attempted: true,
            credential_refused: false,
            used,
            answer: answer.map(|(status, body)| (status, redactor.redact(&body))),
        }
    }

    pub fn open_loopback(&self, port: u16) {
        self.shared
            .daemon_loopback
            .write()
            .expect("opened ports")
            .insert(port);
    }

    pub fn close_loopback(&self, port: u16) {
        self.shared
            .daemon_loopback
            .write()
            .expect("opened ports")
            .remove(&port);
    }

    fn opened(&self, call: &DaemonCall) -> Option<IpAddr> {
        let bare = call.host.trim_start_matches('[').trim_end_matches(']');
        let ip = match bare {
            "localhost" => IpAddr::V4(Ipv4Addr::LOCALHOST),
            other => other.parse::<IpAddr>().ok()?,
        };
        let loopback =
            ip == IpAddr::V4(Ipv4Addr::LOCALHOST) || ip == IpAddr::V6(Ipv6Addr::LOCALHOST);
        let port = call.port.unwrap_or(80);
        let open = self
            .shared
            .daemon_loopback
            .read()
            .expect("opened ports")
            .contains(&port);
        (loopback && open).then_some(ip)
    }
}

pub(super) fn request(
    call: &DaemonCall,
    mut swap: Option<&mut Swap>,
) -> Result<Request<Full<Bytes>>, String> {
    let mut headers = HeaderMap::new();
    for (name, value) in &call.headers {
        let name =
            HeaderName::from_bytes(name.as_bytes()).map_err(|e| format!("header {name:?}: {e}"))?;
        let swapped = swap.as_mut().map_or_else(
            || value.as_bytes().to_vec(),
            |swap| refs::swap_all(value.as_bytes(), *swap),
        );
        let value = HeaderValue::from_bytes(&swapped)
            .map_err(|_| format!("header {name} is not a header value"))?;
        headers.append(name, value);
    }
    super::forward::strip_hop_by_hop(&mut headers);
    headers.insert(
        header::HOST,
        HeaderValue::from_str(&call.authority())
            .map_err(|_| "a host that is not a header value")?,
    );
    headers.insert(
        header::ACCEPT_ENCODING,
        HeaderValue::from_static("identity"),
    );
    let method = match call.method {
        CallMethod::Get => Method::GET,
        CallMethod::Post => Method::POST,
        CallMethod::Head => Method::HEAD,
        CallMethod::Put => Method::PUT,
        CallMethod::Patch => Method::PATCH,
        CallMethod::Delete => Method::DELETE,
    };
    if call.method == CallMethod::Post || !call.body.is_empty() {
        headers.insert(header::CONTENT_LENGTH, HeaderValue::from(call.body.len()));
    }
    let mut request = Request::builder()
        .method(method)
        .uri(&call.path)
        .body(Full::new(Bytes::from(call.body.clone())))
        .map_err(|e| format!("the request: {e}"))?;
    *request.headers_mut() = headers;
    Ok(request)
}

async fn send_tls(
    shared: &Shared,
    call: &DaemonCall,
    request: Request<Full<Bytes>>,
) -> Result<(u16, Vec<u8>), String> {
    let host = &call.host;
    let tcp = shared.tcp(host, call.port.unwrap_or(443)).await?;
    let name = rustls::pki_types::ServerName::try_from(host.to_owned())
        .map_err(|e| format!("{host}: {e}"))?;
    let tls = TlsConnector::from(Arc::clone(&shared.client))
        .connect(name, tcp)
        .await
        .map_err(|e| format!("TLS to {host}: {e}"))?;
    exchange(tls, host, request).await
}

async fn exchange<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    stream: S,
    host: &str,
    request: Request<Full<Bytes>>,
) -> Result<(u16, Vec<u8>), String> {
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .map_err(|e| format!("{host}: {e}"))?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let response = sender
        .send_request(request)
        .await
        .map_err(|e| format!("{host} gave no answer: {e}"))?;
    let status = response.status().as_u16();
    let body = Limited::new(response.into_body(), MAX_ANSWER)
        .collect()
        .await
        .map_err(|e| format!("reading {host}'s answer: {e}"))?
        .to_bytes();
    Ok((status, body.to_vec()))
}

pub(super) struct Swap {
    shared: Arc<Shared>,
    credential: Option<CredentialRef>,
    host: String,
    used: Option<UseOutcome>,
}

impl Decide for Swap {
    fn decide(&mut self, reference: CredentialRef, out: &mut Vec<u8>) -> bool {
        if Some(reference) != self.credential {
            return false;
        }
        match self.shared.vault.take_for_daemon(reference, &self.host) {
            Ok(value) => {
                out.extend_from_slice(value.expose());
                self.used = Some(UseOutcome::Injected);
                true
            }
            Err(Denied::Refused(refusal)) => {
                self.used = Some(UseOutcome::Refused(refusal));
                false
            }
            Err(Denied::Unknown) => false,
        }
    }
}
