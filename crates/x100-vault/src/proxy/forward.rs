use std::convert::Infallible;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};

use base64::Engine;
use bytes::Bytes;
use http::header::{self, HeaderMap, HeaderName, HeaderValue};
use http::{Method, Request, Response, StatusCode, Uri};
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Empty, Full};
use hyper::body::Incoming;
use hyper::client::conn::http1::SendRequest;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio_rustls::{TlsAcceptor, TlsConnector};
use x100_core::action::{GitHeaders, egress_path, git_service};
use x100_core::credential::{UseOutcome, Via};
use x100_core::id::CredentialRef;

use super::body::{BoxError, Transformed};
use super::{Admit, EgressOutcome, EgressReport, Shared, private};
use crate::refs::{self, Decide};
use crate::scope::Requester;
use crate::store::Denied;

type Body = BoxBody<Bytes, BoxError>;
#[derive(Default)]
struct Upstream {
    sender: tokio::sync::Mutex<Option<SendRequest<Body>>>,
    found: tokio::sync::Mutex<Option<Vec<SocketAddr>>>,
}

pub(crate) struct RouteCtx {
    pub(crate) shared: Arc<Shared>,
    pub(crate) requester: Requester,
    pub(crate) token: String,
    pub(crate) pass_through: std::collections::BTreeSet<String>,
    pub(crate) provider: std::collections::BTreeSet<String>,
    pub(crate) drops: Vec<(String, String, String)>,
    pub(crate) closed: watch::Receiver<()>,
}

impl RouteCtx {
    fn spawn(&self, work: impl Future<Output = ()> + Send + 'static) {
        let mut closed = self.closed.clone();
        tokio::spawn(async move {
            tokio::select! {
                _ = closed.changed() => {}
                () = work => {}
            }
        });
    }
}

struct Target {
    tls: bool,
    host: String,
    port: u16,
}

impl Target {
    fn authority(&self) -> Option<HeaderValue> {
        let usual = if self.tls { 443 } else { 80 };
        let named = match self.port == usual {
            true => self.host.clone(),
            false => format!("{}:{}", self.host, self.port),
        };
        HeaderValue::try_from(named).ok()
    }
}

pub(crate) async fn accept(listener: TcpListener, ctx: Arc<RouteCtx>) {
    while let Ok((stream, _)) = listener.accept().await {
        let conn = Arc::clone(&ctx);
        ctx.spawn(async move {
            let service = service_fn(move |req| {
                let ctx = Arc::clone(&conn);
                async move { Ok::<_, Infallible>(outer(req, ctx).await) }
            });
            let _ = http1::Builder::new()
                .serve_connection(TokioIo::new(stream), service)
                .with_upgrades()
                .await;
        });
    }
}

async fn outer(req: Request<Incoming>, ctx: Arc<RouteCtx>) -> Response<Body> {
    if !authorised(req.headers(), &ctx.token) {
        let mut response = plain(
            StatusCode::PROXY_AUTHENTICATION_REQUIRED,
            "proxy token required",
        );
        response.headers_mut().insert(
            header::PROXY_AUTHENTICATE,
            HeaderValue::from_static("Basic realm=\"x100\""),
        );
        return response;
    }
    if req.method() == Method::CONNECT {
        let Some((host, port)) = req
            .uri()
            .authority()
            .map(|a| (a.host().to_owned(), a.port_u16().unwrap_or(443)))
        else {
            return plain(StatusCode::BAD_REQUEST, "CONNECT needs host:port");
        };
        if ctx.shared.is_refused(&host) {
            let report = Report::new(&ctx, "CONNECT", &host, port);
            report.finish(EgressOutcome::HostRefused);
            return plain(StatusCode::FORBIDDEN, "host refused");
        }
        if ctx.pass_through.contains(&host.to_ascii_lowercase()) {
            return relay(
                req,
                Target {
                    tls: true,
                    host,
                    port,
                },
                &ctx,
            )
            .await;
        }
        let tunnel_ctx = Arc::clone(&ctx);
        ctx.spawn(async move {
            if let Ok(upgraded) = hyper::upgrade::on(req).await {
                tunnel(
                    upgraded,
                    Target {
                        tls: true,
                        host,
                        port,
                    },
                    tunnel_ctx,
                )
                .await;
            }
        });
        return Response::new(empty());
    }
    let uri = req.uri();
    match (uri.scheme_str(), uri.host()) {
        (Some("http"), Some(host)) => {
            let target = Target {
                tls: false,
                host: host.to_owned(),
                port: uri.port_u16().unwrap_or(80),
            };
            forward(req, &target, &ctx, &Upstream::default()).await
        }
        _ => plain(
            StatusCode::BAD_REQUEST,
            "send absolute-form http:// requests or CONNECT",
        ),
    }
}

fn authorised(headers: &HeaderMap, token: &str) -> bool {
    let Some(given) = headers
        .get(header::PROXY_AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Basic "))
        .and_then(|v| {
            base64::engine::general_purpose::STANDARD
                .decode(v.trim())
                .ok()
        })
    else {
        return false;
    };
    let password = given
        .iter()
        .position(|&b| b == b':')
        .map_or(&given[..0], |i| &given[i + 1..]);
    password.len() == token.len()
        && password
            .iter()
            .zip(token.as_bytes())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0
}

async fn relay(req: Request<Incoming>, target: Target, ctx: &Arc<RouteCtx>) -> Response<Body> {
    let report = Report::new(ctx, "CONNECT", &target.host, target.port);
    let mut upstream = match tokio::time::timeout(CONNECT_TIMEOUT, tcp(&target, ctx)).await {
        Ok(Ok(tcp)) => tcp,
        Ok(Err(e)) => {
            report.finish(EgressOutcome::Failed(e));
            return plain(
                StatusCode::BAD_GATEWAY,
                "the proxy could not reach the host",
            );
        }
        Err(_) => {
            report.finish(EgressOutcome::Failed("connecting timed out".into()));
            return plain(
                StatusCode::GATEWAY_TIMEOUT,
                "the proxy could not reach the host",
            );
        }
    };
    report.finish(EgressOutcome::Tunnelled);
    ctx.spawn(async move {
        if let Ok(upgraded) = hyper::upgrade::on(req).await {
            let _ = tokio::io::copy_bidirectional(&mut TokioIo::new(upgraded), &mut upstream).await;
        }
    });
    Response::new(empty())
}

async fn tcp(target: &Target, ctx: &RouteCtx) -> Result<TcpStream, String> {
    let found = find(target, ctx).await?;
    connect_to(&found, target).await
}

async fn find(target: &Target, ctx: &RouteCtx) -> Result<Vec<SocketAddr>, String> {
    let (host, port) = (&target.host, target.port);
    tokio::time::timeout(CONNECT_TIMEOUT, ctx.shared.find_elsewhere(host, port))
        .await
        .map_err(|_| format!("looking up {host} timed out"))?
}

async fn connect_to(found: &[SocketAddr], target: &Target) -> Result<TcpStream, String> {
    TcpStream::connect(found)
        .await
        .map_err(|e| format!("connecting to {}:{}: {e}", target.host, target.port))
}

async fn tunnel(upgraded: hyper::upgrade::Upgraded, target: Target, ctx: Arc<RouteCtx>) {
    let Ok(config) = ctx.shared.authority.server_config(&target.host) else {
        return;
    };
    let Ok(tls) = TlsAcceptor::from(config)
        .accept(TokioIo::new(upgraded))
        .await
    else {
        return;
    };
    let target = Arc::new(target);
    let upstream = Arc::new(Upstream::default());
    let service = service_fn(move |req| {
        let (target, ctx, upstream) =
            (Arc::clone(&target), Arc::clone(&ctx), Arc::clone(&upstream));
        async move { Ok::<_, Infallible>(forward(req, &target, &ctx, &upstream).await) }
    });
    let _ = http1::Builder::new()
        .serve_connection(TokioIo::new(tls), service)
        .await;
}

async fn forward(
    req: Request<Incoming>,
    target: &Target,
    ctx: &RouteCtx,
    upstream: &Upstream,
) -> Response<Body> {
    let raw = req.uri().to_string();
    let header = |name: header::HeaderName| {
        let values: Vec<_> = req
            .headers()
            .get_all(name)
            .iter()
            .map(|v| String::from_utf8_lossy(v.as_bytes()))
            .collect();
        (!values.is_empty()).then(|| values.join(", "))
    };
    let (content_type, accept) = (header(header::CONTENT_TYPE), header(header::ACCEPT));
    let headers = GitHeaders {
        content_type: content_type.as_deref(),
        accept: accept.as_deref(),
    };
    let (path, git) = (egress_path(&raw), git_service(&raw, headers));
    let mut report =
        Report::new(ctx, req.method().as_str(), &target.host, target.port).at(&path, git);
    if ctx.shared.is_refused(&target.host) {
        report.finish(EgressOutcome::HostRefused);
        return plain(StatusCode::FORBIDDEN, "host refused");
    }
    let host = target.host.to_ascii_lowercase();
    if ctx
        .drops
        .iter()
        .any(|(m, h, p)| m == req.method().as_str() && *h == host && p == req.uri().path())
    {
        report.finish(EgressOutcome::Dropped);
        return plain(StatusCode::ACCEPTED, "{}");
    }
    if !ctx.provider.contains(&target.host.to_ascii_lowercase()) {
        let Some(admission) = ctx.shared.admission.get() else {
            report.finish(EgressOutcome::NotAdmitted);
            return plain(
                StatusCode::FORBIDDEN,
                "x100's gate is not ready, so nothing goes out yet",
            );
        };
        let method = req.method().as_str().to_owned();
        let ask = |private: Vec<IpAddr>| {
            let (method, path) = (&method, &path);
            async move {
                admission
                    .admit(ctx.requester, method, &target.host, path, git, &private)
                    .await
            }
        };
        let named = private::named_by(&target.host);
        let by_address = !named.is_empty();
        report = match report.ruled(ask(named).await) {
            Ok(report) => report,
            Err(why) => return plain(StatusCode::FORBIDDEN, &why),
        };
        let found = match upstream.find(target, ctx).await {
            Ok(found) => found,
            Err(e) => {
                report.finish(EgressOutcome::Failed(e));
                return unreachable_host();
            }
        };
        let private = private::among(&found);
        if !by_address
            && !private.is_empty()
            && admission
                .asks_about(ctx.requester, &target.host, &private)
                .await
        {
            report.finish(EgressOutcome::Failed(format!(
                "not sent: {} leads to a private address, which is asked about on its own",
                target.host
            )));
            let asked = Report::new(ctx, &method, &target.host, target.port)
                .at(&path, git)
                .to(&private);
            report = match asked.ruled(ask(private).await) {
                Ok(report) => report,
                Err(why) => return plain(StatusCode::FORBIDDEN, &why),
            };
        }
    }
    let head_request = req.method() == Method::HEAD;
    let (mut parts, body) = req.into_parts();
    let mut decide = Swap {
        shared: Arc::clone(&ctx.shared),
        requester: ctx.requester,
        via: Via::Proxy {
            host: target.host.clone(),
        },
        report: Arc::clone(&report.0),
    };
    strip_hop_by_hop(&mut parts.headers);
    let Some(authority) = target.authority() else {
        return plain(StatusCode::BAD_REQUEST, "bad request target");
    };
    parts.headers.insert(header::HOST, authority);
    swap_headers(&mut parts.headers, &mut decide);
    parts.headers.insert(
        header::ACCEPT_ENCODING,
        HeaderValue::from_static("identity"),
    );
    drop(decide);
    parts.uri = match origin_form(&parts.uri) {
        Some(uri) => uri,
        None => return plain(StatusCode::BAD_REQUEST, "bad request target"),
    };
    let body = body.map_err(BoxError::from).boxed();
    let response = send(upstream, target, ctx, Request::from_parts(parts, body)).await;
    match response {
        Ok(response) => {
            report.finish(EgressOutcome::Answered(response.status().as_u16()));
            redact_response(response, head_request, ctx)
        }
        Err(e) => {
            report.finish(EgressOutcome::Failed(e));
            unreachable_host()
        }
    }
}

fn unreachable_host() -> Response<Body> {
    plain(
        StatusCode::BAD_GATEWAY,
        "the proxy could not reach the host",
    )
}

impl Upstream {
    async fn find(&self, target: &Target, ctx: &RouteCtx) -> Result<Vec<SocketAddr>, String> {
        let mut found = self.found.lock().await;
        if let Some(found) = &*found {
            return Ok(found.clone());
        }
        let now = find(target, ctx).await?;
        *found = Some(now.clone());
        Ok(now)
    }
}

fn redact_response(
    response: Response<Incoming>,
    head_request: bool,
    ctx: &RouteCtx,
) -> Response<Body> {
    let (mut parts, body) = response.into_parts();
    strip_hop_by_hop(&mut parts.headers);
    let redactor = ctx.shared.vault.redactor();
    for value in parts.headers.values_mut() {
        let redacted = redactor.redact(value.as_bytes());
        if redacted != value.as_bytes()
            && let Ok(v) = HeaderValue::from_bytes(&redacted)
        {
            *value = v;
        }
    }
    let bodiless = head_request
        || parts.status == StatusCode::NO_CONTENT
        || parts.status == StatusCode::NOT_MODIFIED;
    if bodiless {
        return Response::from_parts(parts, body.map_err(BoxError::from).boxed());
    }
    parts.headers.remove(header::CONTENT_LENGTH);
    Response::from_parts(parts, Transformed::new(body, redactor.stream()).boxed())
}

async fn send(
    upstream: &Upstream,
    target: &Target,
    ctx: &RouteCtx,
    req: Request<Body>,
) -> Result<Response<Incoming>, String> {
    let mut slot = upstream.sender.lock().await;
    if let Some(sender) = slot.as_mut()
        && sender.ready().await.is_err()
    {
        *slot = None;
    }
    if slot.is_none() {
        match connect(upstream, target, ctx).await {
            Ok(sender) => *slot = Some(sender),
            Err(e) => {
                *upstream.found.lock().await = None;
                return Err(e);
            }
        }
    }
    let sender = slot.as_mut().expect("connected above");
    sender
        .send_request(req)
        .await
        .map_err(|e| format!("upstream: {e}"))
}

pub(super) const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

async fn connect(
    upstream: &Upstream,
    target: &Target,
    ctx: &RouteCtx,
) -> Result<SendRequest<Body>, String> {
    let found = upstream.find(target, ctx).await?;
    tokio::time::timeout(CONNECT_TIMEOUT, connect_now(&found, target, ctx))
        .await
        .map_err(|_| format!("connecting to {}:{} timed out", target.host, target.port))?
}

async fn connect_now(
    found: &[SocketAddr],
    target: &Target,
    ctx: &RouteCtx,
) -> Result<SendRequest<Body>, String> {
    let tcp = connect_to(found, target).await?;
    if !target.tls {
        return handshake(TokioIo::new(tcp), ctx).await;
    }
    let name = rustls::pki_types::ServerName::try_from(target.host.clone())
        .map_err(|e| format!("{}: {e}", target.host))?;
    let tls = TlsConnector::from(Arc::clone(&ctx.shared.client))
        .connect(name, tcp)
        .await
        .map_err(|e| format!("TLS to {}: {e}", target.host))?;
    handshake(TokioIo::new(tls), ctx).await
}

async fn handshake<IO>(io: IO, ctx: &RouteCtx) -> Result<SendRequest<Body>, String>
where
    IO: hyper::rt::Read + hyper::rt::Write + Unpin + Send + 'static,
{
    let (sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .map_err(|e| format!("upstream handshake: {e}"))?;
    ctx.spawn(async move {
        let _ = conn.await;
    });
    Ok(sender)
}

pub(super) fn strip_hop_by_hop(headers: &mut HeaderMap) {
    let named: Vec<HeaderName> = headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .filter_map(|n| HeaderName::from_bytes(n.trim().as_bytes()).ok())
        .collect();
    for name in named {
        headers.remove(name);
    }
    for name in [
        header::CONNECTION,
        header::PROXY_AUTHORIZATION,
        header::PROXY_AUTHENTICATE,
        header::TE,
        header::TRAILER,
        header::TRANSFER_ENCODING,
        header::UPGRADE,
    ] {
        headers.remove(name);
    }
    headers.remove("proxy-connection");
    headers.remove("keep-alive");
}

fn swap_headers(headers: &mut HeaderMap, decide: &mut Swap) {
    for value in headers.values_mut() {
        if memchr::memmem::find(value.as_bytes(), b"ref_").is_none() {
            continue;
        }
        let swapped = refs::swap_all(value.as_bytes(), decide);
        if let Ok(v) = HeaderValue::from_bytes(&swapped) {
            *value = v;
        }
    }
}

fn origin_form(uri: &Uri) -> Option<Uri> {
    let target = uri.path_and_query().map_or("/", |pq| pq.as_str());
    Uri::try_from(target).ok()
}

struct Swap {
    shared: Arc<Shared>,
    requester: Requester,
    via: Via,
    report: Arc<Pending>,
}

impl Decide for Swap {
    fn decide(&mut self, reference: CredentialRef, out: &mut Vec<u8>) -> bool {
        match self
            .shared
            .vault
            .take(reference, &self.requester, &self.via)
        {
            Ok(value) => {
                out.extend_from_slice(value.expose());
                self.report.record(reference, UseOutcome::Injected);
                true
            }
            Err(Denied::Refused(refusal)) => {
                self.report.record(reference, UseOutcome::Refused(refusal));
                false
            }
            Err(Denied::Unknown) => false,
        }
    }
}

struct Pending {
    shared: Arc<Shared>,
    report: Mutex<EgressReport>,
}

impl Pending {
    fn record(&self, reference: CredentialRef, outcome: UseOutcome) {
        let mut report = self.report.lock().expect("report");
        if !report
            .uses
            .iter()
            .any(|(r, o)| *r == reference && *o == outcome)
        {
            report.uses.push((reference, outcome));
        }
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        if let Ok(report) = self.report.get_mut() {
            let _ = self.shared.reports.send(report.clone());
        }
    }
}

struct Report(Arc<Pending>);

impl Report {
    fn new(ctx: &RouteCtx, method: &str, host: &str, port: u16) -> Self {
        Self(Arc::new(Pending {
            shared: Arc::clone(&ctx.shared),
            report: Mutex::new(EgressReport {
                requester: ctx.requester,
                method: method.to_owned(),
                host: host.to_owned(),
                port,
                path: String::new(),
                git: None,
                action: None,
                private: private::named_by(host),
                uses: Vec::new(),
                outcome: EgressOutcome::Failed("the request was abandoned".into()),
            }),
        }))
    }

    fn at(self, path: &str, git: Option<x100_core::action::GitService>) -> Self {
        {
            let mut report = self.0.report.lock().expect("report");
            report.path = path.to_owned();
            report.git = git;
        }
        self
    }

    fn to(self, private: &[IpAddr]) -> Self {
        self.0.report.lock().expect("report").private = private.to_vec();
        self
    }

    fn ruled(self, admitted: Admit) -> Result<Self, String> {
        match admitted {
            Admit::Go { action } => {
                self.of(action);
                Ok(self)
            }
            Admit::Refuse { action, why } => {
                if let Some(action) = action {
                    self.of(action);
                }
                self.finish(EgressOutcome::NotAdmitted);
                Err(why)
            }
        }
    }

    fn of(&self, action: x100_core::id::ActionId) {
        self.0.report.lock().expect("report").action = Some(action);
    }

    fn finish(self, outcome: EgressOutcome) {
        self.0.report.lock().expect("report").outcome = outcome;
    }
}

fn empty() -> Body {
    Empty::new().map_err(|e| match e {}).boxed()
}

fn plain(status: StatusCode, text: &str) -> Response<Body> {
    let mut response = Response::new(
        Full::new(Bytes::from(text.to_owned()))
            .map_err(|e| match e {})
            .boxed(),
    );
    *response.status_mut() = status;
    response
}
