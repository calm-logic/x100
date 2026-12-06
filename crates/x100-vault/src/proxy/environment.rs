//! The scoped path for a daemon call on behalf of an environment operation.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};

use bytes::Bytes;
use http::{HeaderMap, HeaderName, HeaderValue, Request};
use http_body_util::{BodyExt, Full};
use hyper::body::Body;
use hyper_util::rt::TokioIo;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use x100_core::credential::{UseOutcome, Via};
use x100_core::environment::http::{
    AuthHeaderTemplate, DigestCoverage, HttpOutput, sensitive_field,
};

use super::{Called, DaemonCall, Proxy, Scheme, canonical_host};
use crate::{Redactor, Requester};

const TRANSFER_LIMIT: usize = 1 << 20;
const DISPLAY_LIMIT: usize = 16 << 10;
const HEADER_LIMIT: usize = 8 << 10;
const HEADER_END: &[u8] = b"\r\n\r\n";

#[derive(Clone)]
pub struct EnvironmentCall {
    pub requester: Requester,
    pub address: SocketAddr,
    pub allowed_addresses: BTreeSet<IpAddr>,
    pub auth_header_template: Option<AuthHeaderTemplate>,
    pub allowed_response_headers: BTreeSet<String>,
    /// Set for production, even if there are no approved fields.
    pub approved_response_fields: Option<BTreeSet<String>>,
}

impl Proxy {
    pub fn environment_credential_available(
        &self,
        project: x100_core::id::ProjectId,
        reference: x100_core::id::CredentialRef,
        authority: &str,
    ) -> bool {
        self.shared.vault.get(reference).is_some_and(|credential| {
            credential.visible_to(project)
                && crate::scope::check_daemon(&credential, authority).is_ok()
        })
    }

    /// Resolve once before approval. The chosen socket address is part of the operation, and
    /// dispatch checks it again without making another DNS lookup.
    pub async fn environment_address(
        &self,
        host: &str,
        port: u16,
        scheme: Scheme,
        allowed: &BTreeSet<IpAddr>,
    ) -> Result<SocketAddr, String> {
        let shared = &self.shared;
        let host = canonical_host(host);
        if shared
            .refused
            .read()
            .expect("refused hosts")
            .contains(&host)
        {
            return Err("the proxy refuses this destination".into());
        }
        let addrs: Vec<_> = if let Some(resolved) = shared.resolve.get(&host) {
            vec![SocketAddr::new(resolved.ip, resolved.port.unwrap_or(port))]
        } else if shared.closed {
            return Err("the proxy refuses this destination".into());
        } else {
            tokio::net::lookup_host((bare_host(&host), port))
                .await
                .map_err(|_| "environment DNS lookup failed")?
                .collect()
        };
        addrs
            .into_iter()
            .find(|addr| addr.port() == port && permitted(addr.ip(), scheme, allowed))
            .ok_or_else(|| "no resolved address is permitted for this capability".into())
    }

    pub(super) async fn call_environment(
        &self,
        call: DaemonCall,
        scope: EnvironmentCall,
    ) -> Called {
        let attempted = AtomicBool::new(false);
        let sent = Arc::new(AtomicBool::new(false));
        let mut used = None;
        let mut credential_refused = false;
        let mut credential_redactor = None;
        let answer = async {
            if scope.address.port() != call.effective_port()
                || !permitted(scope.address.ip(), call.scheme, &scope.allowed_addresses)
                || self
                    .shared
                    .refused
                    .read()
                    .expect("refused hosts")
                    .contains(&call.host)
            {
                return Err("the proxy refuses this destination");
            }
            let request = super::call::request(&call, None).map_err(|_| "invalid HTTP request")?;
            let authenticate = |request: &mut Request<Full<Bytes>>| {
                match (call.credential, scope.auth_header_template.as_ref()) {
                    (None, None) => {}
                    (Some(reference), Some(auth)) => {
                        let (name, prefix) =
                            auth.parts().ok_or("invalid authentication template")?;
                        let via = Via::Proxy {
                            host: call.authority(),
                        };
                        let value = self
                            .shared
                            .vault
                            .take(reference, &scope.requester, &via)
                            .map_err(|denied| {
                                credential_refused = true;
                                if let crate::store::Denied::Refused(reason) = denied {
                                    used = Some(UseOutcome::Refused(reason));
                                }
                                "environment credential was refused"
                            })?;
                        let mut header = prefix.as_bytes().to_vec();
                        header.extend_from_slice(value.expose());
                        let mut header = HeaderValue::from_bytes(&header).map_err(|_| {
                            credential_refused = true;
                            "environment credential is not a valid header value"
                        })?;
                        header.set_sensitive(true);
                        request
                            .headers_mut()
                            .insert(HeaderName::from_static(name), header);
                        credential_redactor = Some(Redactor::for_values(&[(reference, &value)]));
                    }
                    _ => return Err("incomplete environment authentication configuration"),
                }
                Ok(())
            };
            let tcp = TcpStream::connect(scope.address)
                .await
                .map_err(|_| "environment connection failed")?;
            let peer = tcp
                .peer_addr()
                .map_err(|_| "environment peer could not be verified")?;
            if peer != scope.address || !permitted(peer.ip(), call.scheme, &scope.allowed_addresses)
            {
                return Err("connected address is outside the capability grant");
            }
            if call.scheme == Scheme::Http {
                exchange(tcp, request, &attempted, &sent, &scope, authenticate).await
            } else {
                let server =
                    rustls::pki_types::ServerName::try_from(bare_host(&call.host).to_owned())
                        .map_err(|_| "invalid environment TLS name")?;
                let tls = TlsConnector::from(Arc::clone(&self.shared.client))
                    .connect(server, tcp)
                    .await
                    .map_err(|_| "environment TLS failed")?;
                exchange(tls, request, &attempted, &sent, &scope, authenticate).await
            }
        };
        let answer = tokio::time::timeout(call.timeout, answer)
            .await
            .unwrap_or(Err("environment HTTP request timed out"));
        let attempted = attempted.into_inner();
        if credential_redactor.is_some() && sent.load(Ordering::Relaxed) {
            used = Some(UseOutcome::Injected);
        }
        match answer {
            Ok(raw) => {
                let redactor = self.shared.vault.redactor();
                let output = sanitize(raw, &scope, &redactor, credential_redactor.as_ref());
                Called {
                    used,
                    attempted,
                    credential_refused,
                    answer: Ok((output.status, Vec::new())),
                    output: Some(output),
                }
            }
            Err(why) => Called {
                used,
                attempted,
                credential_refused,
                answer: Err(why.into()),
                output: None,
            },
        }
    }
}

fn bare_host(host: &str) -> &str {
    host.trim_start_matches('[').trim_end_matches(']')
}

fn permitted(ip: IpAddr, scheme: Scheme, allowed: &BTreeSet<IpAddr>) -> bool {
    let ip = match ip {
        IpAddr::V6(ip) => ip.to_ipv4_mapped().map_or(IpAddr::V6(ip), IpAddr::V4),
        ip => ip,
    };
    if ip.is_unspecified() || ip.is_multicast() || ip == IpAddr::V4(Ipv4Addr::BROADCAST) {
        return false;
    }
    if scheme == Scheme::Http {
        return ip.is_loopback() && allowed.contains(&ip);
    }
    if !allowed.is_empty() {
        return allowed.contains(&ip);
    }
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !ip.is_private()
                && !ip.is_loopback()
                && !ip.is_link_local()
                && !ip.is_documentation()
                && a != 0
                && a < 224
                && !(a == 100 && (64..128).contains(&b))
                && !(a == 192 && b == 0 && (c == 0 || c == 2))
                && !(a == 192 && b == 88 && c == 99)
                && !(a == 198 && (b == 18 || b == 19))
        }
        IpAddr::V6(ip) => {
            let [a, b, ..] = ip.segments();
            (0x2000..0x4000).contains(&a)
                && a != 0x2002
                && !(a == 0x2001 && (b < 0x0200 || b == 0x0db8))
                && a != 0x3fff
        }
    }
}

struct Raw {
    status: u16,
    headers: HeaderMap,
    body: Vec<u8>,
    truncated: bool,
}

async fn exchange<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    stream: S,
    mut request: Request<Full<Bytes>>,
    attempted: &AtomicBool,
    sent: &Arc<AtomicBool>,
    scope: &EnvironmentCall,
    authenticate: impl FnOnce(&mut Request<Full<Bytes>>) -> Result<(), &'static str>,
) -> Result<Raw, &'static str> {
    let stream = Outbound {
        stream,
        sent: Arc::clone(sent),
        header_end: 0,
    };
    let (mut sender, conn) = hyper::client::conn::http1::Builder::new()
        .max_buf_size(HEADER_LIMIT * 2)
        .handshake(TokioIo::new(stream))
        .await
        .map_err(|_| "environment HTTP connection failed")?;
    authenticate(&mut request)?;
    // Cancel the underlying exchange when the hard limit or timeout ends this call.
    let task = tokio::spawn(conn);
    let _stop = StopConnection(task.abort_handle());
    attempted.store(true, Ordering::Relaxed);
    let response = sender
        .send_request(request)
        .await
        .map_err(|_| "environment gave no HTTP response")?;
    let status = response.status().as_u16();
    let (parts, mut incoming) = response.into_parts();
    let headers = parts.headers;
    let mut body = Vec::new();
    let mut truncated = false;
    if scope.approved_response_fields.is_some() && !(200..300).contains(&status) {
        return Ok(Raw {
            status,
            headers: HeaderMap::new(),
            body,
            truncated,
        });
    }
    while let Some(frame) = incoming.frame().await {
        let frame = frame.map_err(|_| "environment HTTP response was interrupted")?;
        if let Ok(data) = frame.into_data() {
            let available = TRANSFER_LIMIT - body.len();
            body.extend_from_slice(&data[..available.min(data.len())]);
            if data.len() >= available {
                truncated = data.len() > available || !incoming.is_end_stream();
                break;
            }
        }
    }
    Ok(Raw {
        status,
        headers,
        body,
        truncated,
    })
}

/// Observe the flushed headers so a lost response still records an injection that was sent.
struct Outbound<S> {
    stream: S,
    sent: Arc<AtomicBool>,
    header_end: usize,
}

impl<S: AsyncRead + Unpin> AsyncRead for Outbound<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Outbound<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let n = std::task::ready!(Pin::new(&mut self.stream).poll_write(cx, buf))?;
        if self.header_end < HEADER_END.len() {
            for &byte in &buf[..n] {
                self.header_end = if byte == HEADER_END[self.header_end] {
                    self.header_end + 1
                } else {
                    usize::from(byte == HEADER_END[0])
                };
                if self.header_end == HEADER_END.len() {
                    break;
                }
            }
        }
        Poll::Ready(Ok(n))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        std::task::ready!(Pin::new(&mut self.stream).poll_flush(cx))?;
        if self.header_end == HEADER_END.len() {
            self.sent.store(true, Ordering::Relaxed);
        }
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

struct StopConnection(tokio::task::AbortHandle);

impl Drop for StopConnection {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn sanitize(
    raw: Raw,
    scope: &EnvironmentCall,
    redactor: &Redactor,
    injected: Option<&Redactor>,
) -> HttpOutput {
    let redact = |s: &str| {
        let s = injected.map_or_else(|| s.to_owned(), |r| r.remask(s));
        redactor.remask(&s)
    };
    let mut headers = BTreeMap::new();
    for name in &scope.allowed_response_headers {
        let values: Vec<_> = raw
            .headers
            .get_all(name)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .map(&redact)
            .collect();
        if !values.is_empty() {
            headers.insert(name.clone(), values);
        }
    }
    let body = if let Some(fields) = &scope.approved_response_fields {
        match (!raw.truncated)
            .then(|| serde_json::from_slice::<Value>(&raw.body).ok())
            .flatten()
        {
            Some(Value::Object(object)) => {
                let filtered: BTreeMap<_, _> = fields
                    .iter()
                    .filter_map(|key| {
                        let value = object.get(key)?;
                        if sensitive_field(key) || value.is_array() || value.is_object() {
                            return None;
                        }
                        let value = redact_json(value.clone(), &redact);
                        Some((redact(key), value))
                    })
                    .collect();
                serde_json::to_string(&filtered).expect("filtered JSON serializes")
            }
            _ => String::new(),
        }
    } else if !raw.truncated {
        match serde_json::from_slice::<Value>(&raw.body) {
            Ok(value) => serde_json::to_string(&redact_json(value, &redact))
                .expect("redacted JSON serializes"),
            Err(_) => redact(&String::from_utf8_lossy(&raw.body)),
        }
    } else {
        // At a hard cut the final bytes could be the start of a credential.
        let bytes = injected.map_or_else(|| raw.body.clone(), |r| r.mask_prefix(&raw.body));
        let bytes = redactor.mask_prefix(&bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    };
    let digest =
        serde_json::to_vec(&(raw.status, &headers, &body)).expect("HTTP output serializes");
    let mut body = body;
    let display_truncated = body.len() > DISPLAY_LIMIT;
    if display_truncated {
        body.truncate(body.floor_char_boundary(DISPLAY_LIMIT));
    }
    HttpOutput {
        status: raw.status,
        headers,
        body,
        sha256: format!("{:x}", Sha256::digest(digest)),
        digest_covers: if raw.truncated {
            DigestCoverage::Prefix
        } else {
            DigestCoverage::Whole
        },
        display_truncated,
        transfer_truncated: raw.truncated,
    }
}

fn redact_json(value: Value, redact: &impl Fn(&str) -> String) -> Value {
    match value {
        Value::String(s) => Value::String(redact(&s)),
        Value::Array(items) => {
            Value::Array(items.into_iter().map(|v| redact_json(v, redact)).collect())
        }
        Value::Object(object) => Value::Object(
            object
                .into_iter()
                .map(|(k, v)| (redact(&k), redact_json(v, redact)))
                .collect(),
        ),
        value => {
            let wire = value.to_string();
            let safe = redact(&wire);
            if safe == wire {
                value
            } else {
                Value::String(safe)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SecretValue;
    use x100_core::driver::Purpose;
    use x100_core::id::{AgentId, CredentialRef, DriverId, ProjectId};

    fn scope(production: bool) -> EnvironmentCall {
        EnvironmentCall {
            requester: Requester {
                project: ProjectId::from_u128(1),
                agent: AgentId::from_u128(1),
                driver: DriverId::from_u128(1),
                purpose: Purpose::Work,
            },
            address: "127.0.0.1:10".parse().unwrap(),
            allowed_addresses: BTreeSet::new(),
            auth_header_template: None,
            allowed_response_headers: BTreeSet::new(),
            approved_response_fields: production.then(|| BTreeSet::from(["public".into()])),
        }
    }

    #[test]
    fn a_hard_transfer_cut_discards_a_partial_credential_and_digests_the_sanitized_prefix() {
        let secret = SecretValue::from("alpha-credential-test");
        let redactor = Redactor::for_values(&[(CredentialRef::from_u128(1), &secret)]);
        let mut body = vec![b'x'; TRANSFER_LIMIT - 8];
        body.extend_from_slice(b"alpha-cr");
        let output = sanitize(
            Raw {
                status: 200,
                headers: HeaderMap::new(),
                body,
                truncated: true,
            },
            &scope(false),
            &redactor,
            Some(&redactor),
        );
        let complete = serde_json::to_vec(&(
            200,
            BTreeMap::<String, Vec<String>>::new(),
            "x".repeat(TRANSFER_LIMIT - 8),
        ))
        .unwrap();
        assert_eq!(output.sha256, format!("{:x}", Sha256::digest(complete)));
        assert_eq!(output.digest_covers, DigestCoverage::Prefix);
        assert!(output.display_truncated && output.transfer_truncated);
        assert_eq!(output.body.len(), DISPLAY_LIMIT);
    }

    #[test]
    fn truncated_production_json_discloses_no_body_fields() {
        let redactor = Redactor::for_values(&[]);
        let output = sanitize(
            Raw {
                status: 200,
                headers: HeaderMap::new(),
                body: br#"{"public":"first","private":"half"#.to_vec(),
                truncated: true,
            },
            &scope(true),
            &redactor,
            None,
        );
        assert_eq!(output.digest_covers, DigestCoverage::Prefix);
        assert!(output.body.is_empty());
    }

    #[test]
    fn local_and_mapped_addresses_need_an_exact_grant() {
        let ip = |s: &str| s.parse().unwrap();
        let none = BTreeSet::new();
        for s in [
            "127.0.0.1",
            "10.0.0.3",
            "169.254.169.254",
            "100.100.100.200",
            "::1",
            "::ffff:127.0.0.1",
            "fc00::20",
        ] {
            assert!(!permitted(ip(s), Scheme::Https, &none), "{s}");
        }
        let local = BTreeSet::from([ip("127.0.0.1")]);
        assert!(permitted(ip("::ffff:127.0.0.1"), Scheme::Https, &local));
        assert!(permitted(ip("127.0.0.1"), Scheme::Http, &local));
        assert!(!permitted(ip("127.0.0.2"), Scheme::Http, &local));
        assert!(permitted(ip("1.1.1.1"), Scheme::Https, &none));
    }
}
