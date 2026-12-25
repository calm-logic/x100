#[path = "../../x100-sandbox/tests/common/available.rs"]
mod available;
mod common;

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use x100_core::credential::{Credential, Projects, Refusal, UseOutcome};
use x100_core::environment::http::{AuthHeaderTemplate, HttpCredentialUse};
use x100_core::id::CredentialRef;
use x100_vault::{
    CallMethod, DaemonCall, EnvironmentCall, NoKeychain, Proxy, ProxyConfig, Resolved, Scheme,
    SecretValue, Vault,
};

const DECIDER: &str = "decide.x100.test";
const ELSEWHERE: &str = "elsewhere.x100.test";

#[tokio::test]
async fn tls_failure_and_preflight_refusal_leave_the_environment_credential_unused() {
    let untrusted = TestCa::new();
    let server = TestServer::https(Some(untrusted.server_config(&[ALLOWED])), |_req| async {
        respond(200, "unexpected")
    })
    .await;
    let scope = format!("{ALLOWED}:{}", server.port);
    let s = setup_with(&[&scope], Projects::All, None);
    let call = DaemonCall {
        method: CallMethod::Post,
        scheme: Scheme::Https,
        host: ALLOWED.into(),
        port: Some(server.port),
        path: "/api".into(),
        credential: Some(s.reference),
        headers: vec![],
        body: Vec::new(),
        timeout: Duration::from_secs(5),
        environment: Some(EnvironmentCall {
            requester: requester(x100_core::run::RunPurpose::Work),
            address: (Ipv4Addr::LOCALHOST, server.port).into(),
            allowed_addresses: [IpAddr::V4(Ipv4Addr::LOCALHOST)].into(),
            auth_header_template: Some(AuthHeaderTemplate {
                name: "authorization".into(),
                template: "Bearer {credential}".into(),
            }),
            allowed_response_headers: Default::default(),
            approved_response_fields: None,
        }),
    };
    let failed = s.proxy.call(call.clone()).await;
    assert_eq!(failed.answer, Err("environment TLS failed".into()));
    assert_eq!(failed.used, None);
    assert_eq!(
        failed.environment_credential_use(call.credential),
        HttpCredentialUse::NotAttempted
    );
    s.proxy
        .refuse_host(&format!("{}.", ALLOWED.to_ascii_uppercase()));
    let refused = s.proxy.call(call.clone()).await;
    assert_eq!(
        refused.answer,
        Err("the proxy refuses this destination".into())
    );
    assert_eq!(
        refused.environment_credential_use(call.credential),
        HttpCredentialUse::NotAttempted
    );
}

#[tokio::test]
async fn environment_resolution_and_host_refusal_share_the_canonical_name() {
    let s = setup();
    let dotted = format!("{}.", ALLOWED.to_ascii_uppercase());
    let allowed = [IpAddr::V4(Ipv4Addr::LOCALHOST)].into();
    assert_eq!(
        s.proxy
            .environment_address(&dotted, 443, Scheme::Https, &allowed)
            .await
            .unwrap()
            .ip(),
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    );
    s.proxy.refuse_host(&dotted);
    assert_eq!(
        s.proxy
            .environment_address(ALLOWED, 443, Scheme::Https, &allowed)
            .await,
        Err("the proxy refuses this destination".into())
    );
    s.proxy.allow_host(ALLOWED);
    assert!(
        s.proxy
            .environment_address(ALLOWED, 443, Scheme::Https, &allowed)
            .await
            .is_ok()
    );
}

struct Rig {
    _dir: tempfile::TempDir,
    proxy: Proxy,
    reference: CredentialRef,
}

fn rig(ca: &TestCa, port: u16) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let vault = Vault::open(&dir.path().join("vault"), &NoKeychain).unwrap();
    let reference = CredentialRef::from_u128(0x0de1);
    let credential = Credential {
        reference,
        name: "decider".into(),
        scope: scope(&[DECIDER], Projects::Only(Default::default())),
        vault: x100_core::credential::VaultScope::Global,
    };
    vault.add(credential, SecretValue::from(VALUE)).unwrap();
    let at = Resolved {
        ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
        port: Some(port),
    };
    let config = ProxyConfig {
        upstream: x100_vault::UpstreamTrust::Only(vec![ca.cert.clone()]),
        resolve: HashMap::from([(DECIDER.to_owned(), at), (ELSEWHERE.to_owned(), at)]),
        closed: true,
    };
    let authority = vault.authority().unwrap();
    let (proxy, _reports) = Proxy::new(vault, authority, config).unwrap();
    Rig {
        _dir: dir,
        proxy,
        reference,
    }
}

type Got = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

async fn echo(ca: &TestCa) -> (TestServer, Got) {
    let got: Got = Arc::default();
    let log = Arc::clone(&got);
    let server = TestServer::https(Some(ca.server_config(&[DECIDER, ELSEWHERE])), move |req| {
        let log = Arc::clone(&log);
        async move {
            let (parts, body) = body_of(req).await;
            let auth = parts
                .headers
                .get("authorization")
                .map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned())
                .unwrap_or_default();
            log.lock().unwrap().push((auth.clone(), body.clone()));
            let mut out = format!("you sent {auth} and ").into_bytes();
            out.extend(body);
            respond(200, out)
        }
    })
    .await;
    (server, got)
}

fn call(rig: &Rig, host: &str) -> DaemonCall {
    DaemonCall {
        method: CallMethod::Post,
        scheme: Scheme::Https,
        host: host.into(),
        port: None,
        path: "/v1/decisions".into(),
        credential: Some(rig.reference),
        headers: vec![
            ("authorization".into(), format!("Bearer {}", rig.reference)),
            ("content-type".into(), "application/json".into()),
        ],
        body: format!("{{\"input\":\"an agent wrote {}\"}}", rig.reference).into_bytes(),
        timeout: Duration::from_secs(10),
        environment: None,
    }
}

#[tokio::test]
async fn the_key_goes_into_the_headers_for_its_host_and_the_answer_is_redacted() {
    let ca = TestCa::new();
    let (server, got) = echo(&ca).await;
    let rig = rig(&ca, server.port);
    let called = rig.proxy.call(call(&rig, DECIDER)).await;
    assert_eq!(called.used, Some(UseOutcome::Injected));
    let (status, body) = called.answer.expect("an answer");
    assert_eq!(status, 200);
    let (auth, sent) = got.lock().unwrap()[0].clone();
    assert_eq!(auth, format!("Bearer {VALUE}"), "the host got the value");
    let sent = String::from_utf8(sent).unwrap();
    assert!(
        sent.contains(&rig.reference.to_string()),
        "a reference in the body stays one: {sent}"
    );
    assert_no_leak("the answer", &body);
    assert!(String::from_utf8_lossy(&body).contains(&rig.reference.to_string()));
}

#[tokio::test]
async fn another_host_gets_the_reference_and_the_refusal_is_said() {
    let ca = TestCa::new();
    let (server, got) = echo(&ca).await;
    let rig = rig(&ca, server.port);
    let called = rig.proxy.call(call(&rig, ELSEWHERE)).await;
    assert_eq!(
        called.used,
        Some(UseOutcome::Refused(Refusal::HostNotAllowed))
    );
    assert_eq!(called.answer.unwrap().0, 200);
    assert_eq!(
        got.lock().unwrap()[0].0,
        format!("Bearer {}", rig.reference)
    );
}

#[tokio::test]
async fn a_host_the_proxy_refuses_is_not_reached() {
    let ca = TestCa::new();
    let (server, got) = echo(&ca).await;
    let rig = rig(&ca, server.port);
    let called = rig.proxy.call(call(&rig, "not-resolved.x100.test")).await;
    assert_eq!(called.used, None);
    assert!(called.answer.unwrap_err().contains("refuses"));
    assert!(got.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_host_that_never_answers_is_given_up_on() {
    let ca = TestCa::new();
    let server = TestServer::https(Some(ca.server_config(&[DECIDER])), |_| async {
        tokio::time::sleep(Duration::from_secs(60)).await;
        respond(200, "late")
    })
    .await;
    let rig = rig(&ca, server.port);
    let mut slow = call(&rig, DECIDER);
    slow.timeout = Duration::from_millis(300);
    let why = rig.proxy.call(slow).await.answer.unwrap_err();
    assert!(why.contains("did not answer"), "{why}");
}

#[tokio::test]
async fn plain_http_reaches_only_an_opened_loopback_port_and_never_from_a_route() {
    let got: Got = Arc::default();
    let seen = Arc::clone(&got);
    let server = TestServer::https(None, move |req| {
        let seen = Arc::clone(&seen);
        async move {
            let auth = req
                .headers()
                .get("authorization")
                .map(|v| v.to_str().unwrap().to_owned())
                .unwrap_or_default();
            let method = req.method().to_string();
            seen.lock().unwrap().push((auth, method.into_bytes()));
            respond(200, "{}")
        }
    })
    .await;
    let authority = format!("127.0.0.1:{}", server.port);
    let mut s = setup_with(&[&authority], Projects::Only(Default::default()), None);
    let get = DaemonCall {
        method: CallMethod::Get,
        scheme: Scheme::Http,
        host: "127.0.0.1".into(),
        port: Some(server.port),
        path: "/api/projects".into(),
        credential: Some(s.reference),
        headers: vec![("authorization".into(), format!("Bearer {}", s.reference))],
        body: Vec::new(),
        timeout: Duration::from_secs(10),
        environment: None,
    };
    let closed = s.proxy.call(get.clone()).await;
    assert!(closed.answer.unwrap_err().contains("loopback"));
    assert!(got.lock().unwrap().is_empty(), "nothing reached it");

    s.proxy.open_loopback(server.port);
    let called = s.proxy.call(get.clone()).await;
    assert_eq!(called.used, Some(UseOutcome::Injected));
    assert_eq!(called.answer.unwrap().0, 200);
    assert_eq!(
        got.lock().unwrap()[0],
        (format!("Bearer {VALUE}"), b"GET".to_vec())
    );
    let mut other = get.clone();
    other.port = Some(server.port.wrapping_add(1));
    assert!(s.proxy.call(other).await.answer.is_err());

    let route = s
        .proxy
        .open_route(requester(x100_core::run::RunPurpose::Work), &[], &[])
        .await
        .unwrap();
    let tcp = tokio::net::TcpStream::connect(route.addr()).await.unwrap();
    let (mut sender, conn) =
        hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(tcp))
            .await
            .unwrap();
    tokio::spawn(conn);
    let request = http::Request::get(format!("http://{authority}/api/projects"))
        .header("proxy-authorization", proxy_auth(&route))
        .body(empty())
        .unwrap();
    assert_eq!(sender.send_request(request).await.unwrap().status(), 403);
    assert_eq!(
        s.report().await.outcome,
        x100_vault::EgressOutcome::HostRefused
    );
    assert_eq!(got.lock().unwrap().len(), 1, "the route reached nothing");

    s.proxy.close_loopback(server.port);
    assert!(s.proxy.call(get).await.answer.is_err());
}

#[tokio::test]
async fn an_environment_credential_refused_for_the_project_sends_nothing() {
    use x100_core::environment::http::AuthHeaderTemplate;
    use x100_core::run::RunPurpose;
    use x100_vault::EnvironmentCall;

    let ca = TestCa::new();
    let (server, got) = echo(&ca).await;
    let rig = rig(&ca, server.port);
    let mut request = call(&rig, DECIDER);
    request.port = Some(server.port);
    request.environment = Some(EnvironmentCall {
        requester: requester(RunPurpose::Work),
        address: (Ipv4Addr::LOCALHOST, server.port).into(),
        allowed_addresses: [IpAddr::V4(Ipv4Addr::LOCALHOST)].into(),
        auth_header_template: Some(AuthHeaderTemplate {
            name: "authorization".into(),
            template: "Bearer {credential}".into(),
        }),
        allowed_response_headers: Default::default(),
        approved_response_fields: None,
    });
    let called = rig.proxy.call(request).await;
    assert_eq!(
        called.used,
        Some(UseOutcome::Refused(Refusal::ProjectNotAllowed))
    );
    assert!(!called.attempted);
    assert!(called.answer.is_err());
    assert!(got.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_address_of_this_machine_is_for_the_daemon_and_never_for_a_route() {
    let probe = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    if let Err(e) = probe.connect("192.0.2.1:9") {
        return available::missing("network", &format!("no address of its own to try: {e}"));
    }
    let own = probe.local_addr().unwrap().ip();
    let listener = tokio::net::TcpListener::bind((own, 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut s = setup_with(&[], Projects::Only(Default::default()), None);

    let request = DaemonCall {
        method: CallMethod::Get,
        scheme: Scheme::Https,
        host: own.to_string(),
        port: Some(port),
        path: "/".into(),
        credential: None,
        headers: Vec::new(),
        body: Vec::new(),
        timeout: Duration::from_secs(10),
        environment: None,
    };
    let (called, reached) = tokio::join!(s.proxy.call(request), async {
        tokio::time::timeout(Duration::from_secs(10), listener.accept())
            .await
            .is_ok_and(|accepted| accepted.is_ok())
    });
    assert!(reached, "{:?}", called.answer);

    let route = s
        .proxy
        .open_route(requester(x100_core::run::RunPurpose::Work), &[], &[])
        .await
        .unwrap();
    let tcp = tokio::net::TcpStream::connect(route.addr()).await.unwrap();
    let (mut sender, conn) =
        hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(tcp))
            .await
            .unwrap();
    tokio::spawn(conn);
    let connect = http::Request::connect(format!("{own}:{port}"))
        .header("proxy-authorization", proxy_auth(&route))
        .body(empty())
        .unwrap();
    assert_eq!(sender.send_request(connect).await.unwrap().status(), 403);
    assert_eq!(
        s.report().await.outcome,
        x100_vault::EgressOutcome::HostRefused
    );
}
