#[path = "../../x100-sandbox/tests/common/available.rs"]
mod available;
mod common;

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use common::*;
use http::Request;
use x100_core::credential::{Projects, Refusal, UseOutcome};
use x100_core::id::ProjectId;
use x100_core::run::RunPurpose;
use x100_vault::{EgressOutcome, UpstreamTrust};

type Log = Arc<Mutex<Vec<String>>>;

async fn guarded(ca: &TestCa, host: &str, log: Log) -> TestServer {
    TestServer::https(
        Some(ca.server_config(&[host])),
        move |req: Request<hyper::body::Incoming>| {
            let log = Arc::clone(&log);
            async move {
                let auth = req
                    .headers()
                    .get("authorization")
                    .map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned())
                    .unwrap_or_default();
                log.lock().unwrap().push(auth.clone());
                if auth == format!("Bearer {VALUE}") {
                    respond(200, "deployed")
                } else {
                    respond(401, "who are you")
                }
            }
        },
    )
    .await
}

fn bearer(reference: impl std::fmt::Display) -> Request<TestBody> {
    Request::post("/deploy")
        .header("host", ALLOWED)
        .header("authorization", format!("Bearer {reference}"))
        .body(full("{\"app\":\"site\"}"))
        .unwrap()
}

#[tokio::test]
async fn an_authenticated_request_with_only_a_reference_succeeds_and_the_value_is_seen_nowhere() {
    let mut s = setup();
    let allowed_log = Log::default();
    let other_log = Log::default();
    let allowed = guarded(&s.ca, ALLOWED, Arc::clone(&allowed_log)).await;
    let other = guarded(&s.ca, OTHER, Arc::clone(&other_log)).await;
    let route = s
        .proxy
        .open_route(requester(RunPurpose::Work), &[], &[])
        .await
        .unwrap();
    let mut seen_by_client: Vec<u8> = Vec::new();

    let request = bearer(s.reference);
    seen_by_client.extend(format!("{:?}", request).into_bytes());
    let ok = https_via(&route, &s.authority, ALLOWED, allowed.port, request).await;
    assert_eq!((ok.status, ok.text().as_str()), (200, "deployed"));
    seen_by_client.extend(ok.all());
    assert_eq!(
        *allowed_log.lock().unwrap(),
        vec![format!("Bearer {VALUE}")]
    );
    let report = s.report().await;
    assert_eq!(report.host, ALLOWED);
    assert_eq!(report.method, "POST");
    assert_eq!(report.uses, vec![(s.reference, UseOutcome::Injected)]);
    assert_eq!(report.outcome, EgressOutcome::Answered(200));
    seen_by_client.extend(
        format!(
            "{report:?} {:?} {:?}",
            report.credential_uses(),
            report.request()
        )
        .into_bytes(),
    );

    let mut request = bearer(s.reference);
    request.headers_mut().insert("host", OTHER.parse().unwrap());
    seen_by_client.extend(format!("{:?}", request).into_bytes());
    let refused = https_via(&route, &s.authority, OTHER, other.port, request).await;
    assert_eq!(refused.status, 401);
    seen_by_client.extend(refused.all());
    assert_eq!(
        *other_log.lock().unwrap(),
        vec![format!("Bearer {}", s.reference)]
    );
    let report = s.report().await;
    assert_eq!(report.host, OTHER);
    assert_eq!(
        report.uses,
        vec![(s.reference, UseOutcome::Refused(Refusal::HostNotAllowed))]
    );
    seen_by_client.extend(format!("{report:?} {:?}", report.credential_uses()).into_bytes());

    assert_no_leak("what the client side saw", &seen_by_client);
    assert_eq!(
        leaks(format!("x{VALUE}y").as_bytes(), VALUE.as_bytes()),
        vec!["raw"]
    );
}

#[tokio::test]
async fn a_server_that_echoes_the_value_back_is_redacted_on_the_way_to_the_client() {
    let mut s = setup();
    let echo = TestServer::https(Some(s.ca.server_config(&[ALLOWED])), |req| async move {
        let (parts, body) = body_of(req).await;
        let auth = parts
            .headers
            .get("authorization")
            .unwrap()
            .as_bytes()
            .to_vec();
        let mut out = auth.clone();
        out.extend(b"\n");
        out.extend(
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &auth).into_bytes(),
        );
        out.extend(b"\n");
        out.extend(body);
        let mut response = respond(200, out);
        response
            .headers_mut()
            .insert("x-echo", http::HeaderValue::from_bytes(&auth).unwrap());
        response
    })
    .await;
    let route = s
        .proxy
        .open_route(requester(RunPurpose::Work), &[], &[])
        .await
        .unwrap();
    let request = Request::post("/echo?token=".to_owned() + &s.reference.to_string())
        .header("host", ALLOWED)
        .header("authorization", format!("Bearer {}", s.reference))
        .body(full(format!("{{\"key\":\"{}\"}}", s.reference)))
        .unwrap();
    let seen = https_via(&route, &s.authority, ALLOWED, echo.port, request).await;
    assert_eq!(seen.status, 200);
    assert_no_leak("the echoed response", &seen.all());
    let reference = s.reference.to_string();
    assert!(
        seen.text().starts_with(&format!("Bearer {reference}\n")),
        "{}",
        seen.text()
    );
    assert!(
        seen.text()
            .ends_with(&format!("{{\"key\":\"{reference}\"}}")),
        "{}",
        seen.text()
    );
    assert!(
        seen.headers
            .contains(&("x-echo".into(), format!("Bearer {reference}")))
    );
    assert_eq!(
        s.report().await.uses,
        vec![(s.reference, UseOutcome::Injected)]
    );
}

#[tokio::test]
async fn a_reference_in_the_query_or_a_sized_body_goes_out_as_it_is() {
    let mut s = setup();
    let got = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&got);
    let server = TestServer::https(Some(s.ca.server_config(&[ALLOWED])), move |req| {
        let log = Arc::clone(&log);
        async move {
            let (parts, body) = body_of(req).await;
            let length = parts
                .headers
                .get("content-length")
                .map(|v| v.to_str().unwrap().to_owned());
            log.lock()
                .unwrap()
                .push((parts.uri.to_string(), body, length));
            respond(204, "")
        }
    })
    .await;
    let route = s
        .proxy
        .open_route(requester(RunPurpose::Work), &[], &[])
        .await
        .unwrap();
    let body = format!("client_secret={}&grant=x", s.reference);
    let request = Request::post(format!("/token?key={}&n=1", s.reference))
        .header("host", ALLOWED)
        .header("content-length", body.len())
        .body(full(body))
        .unwrap();
    let seen = https_via(&route, &s.authority, ALLOWED, server.port, request).await;
    assert_eq!(seen.status, 204);
    let (uri, body, length) = got.lock().unwrap()[0].clone();
    assert_eq!(uri, format!("/token?key={}&n=1", s.reference));
    let expected = format!("client_secret={}&grant=x", s.reference);
    assert_eq!(String::from_utf8(body).unwrap(), expected);
    assert_eq!(length, Some(expected.len().to_string()));
    assert_eq!(s.report().await.uses, vec![]);
}

#[tokio::test]
async fn a_host_that_answers_from_the_body_cannot_be_made_to_spell_a_value_out() {
    let s = setup();
    let model = TestServer::https(Some(s.ca.server_config(&[ALLOWED])), |req| async move {
        let (parts, body) = body_of(req).await;
        assert_eq!(
            parts.headers["authorization"],
            format!("Bearer {VALUE}").as_str(),
            "the header is still swapped"
        );
        let asked = String::from_utf8(body).unwrap();
        let spelled: Vec<String> = asked.chars().map(String::from).collect();
        respond(200, spelled.join(" "))
    })
    .await;
    let route = s
        .proxy
        .open_route(requester(RunPurpose::Work), &[], &[])
        .await
        .unwrap();
    let asked = s.reference.to_string();
    let request = Request::post("/v1/messages")
        .header("host", ALLOWED)
        .header("authorization", format!("Bearer {}", s.reference))
        .body(full(asked.clone()))
        .unwrap();
    let seen = https_via(&route, &s.authority, ALLOWED, model.port, request).await;
    assert_eq!(seen.status, 200);
    assert_eq!(seen.text().replace(' ', ""), asked);
}

#[tokio::test]
async fn a_request_names_the_host_it_goes_to_whatever_it_said() {
    let s = setup();
    let named = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&named);
    let edge = TestServer::https(Some(s.ca.server_config(&[ALLOWED])), move |req| {
        let log = Arc::clone(&log);
        async move {
            let hosts: Vec<_> = req.headers().get_all("host").iter().cloned().collect();
            log.lock().unwrap().push(hosts);
            respond(204, "")
        }
    })
    .await;
    let route = s
        .proxy
        .open_route(requester(RunPurpose::Work), &[], &[])
        .await
        .unwrap();
    let said: [&[&str]; 4] = [
        &["attacker.test"],
        &[ALLOWED, "attacker.test"],
        &[],
        &[ALLOWED],
    ];
    for hosts in &said {
        let mut request =
            Request::get("/").header("authorization", format!("Bearer {}", s.reference));
        for host in *hosts {
            request = request.header("host", *host);
        }
        let request = request.body(empty()).unwrap();
        https_via(&route, &s.authority, ALLOWED, edge.port, request).await;
    }
    let expected = format!("{ALLOWED}:{}", edge.port);
    let named = named.lock().unwrap();
    assert_eq!(named.len(), said.len(), "every request arrived");
    for hosts in named.iter() {
        assert_eq!(hosts, &[expected.as_str()], "{named:?}");
    }
}

#[tokio::test]
async fn a_project_not_allowed_gets_nothing() {
    let mut s = setup_with(
        &[ALLOWED],
        Projects::Only(BTreeSet::from([ProjectId::from_u128(1)])),
        None,
    );
    let log = Log::default();
    let server = guarded(&s.ca, ALLOWED, Arc::clone(&log)).await;
    let route = s
        .proxy
        .open_route(requester(RunPurpose::Work), &[], &[])
        .await
        .unwrap();
    let seen = https_via(
        &route,
        &s.authority,
        ALLOWED,
        server.port,
        bearer(s.reference),
    )
    .await;
    assert_eq!(seen.status, 401);
    assert_eq!(
        s.report().await.uses,
        vec![(s.reference, UseOutcome::Refused(Refusal::ProjectNotAllowed))]
    );

    assert!(log.lock().unwrap().iter().all(|a| !a.contains(VALUE)));
}

#[tokio::test]
async fn a_refused_host_gets_no_tunnel_and_is_reported() {
    let mut s = setup();
    let log = Log::default();
    let server = guarded(&s.ca, ALLOWED, Arc::clone(&log)).await;
    let route = s
        .proxy
        .open_route(requester(RunPurpose::Work), &[], &[])
        .await
        .unwrap();
    s.proxy.refuse_host("Allowed.X100.test");
    let tcp = tokio::net::TcpStream::connect(route.addr()).await.unwrap();
    let (mut sender, conn) =
        hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(tcp))
            .await
            .unwrap();
    tokio::spawn(conn);
    let connect = Request::connect(format!("{ALLOWED}:{}", server.port))
        .header("proxy-authorization", proxy_auth(&route))
        .body(empty())
        .unwrap();
    assert_eq!(sender.send_request(connect).await.unwrap().status(), 403);
    let report = s.report().await;
    assert_eq!(
        (report.method.as_str(), report.outcome),
        ("CONNECT", EgressOutcome::HostRefused)
    );
    assert!(log.lock().unwrap().is_empty());

    s.proxy.allow_host(ALLOWED);
    let seen = https_via(
        &route,
        &s.authority,
        ALLOWED,
        server.port,
        bearer(s.reference),
    )
    .await;
    assert_eq!(seen.status, 200);
}

#[tokio::test]
async fn the_hosts_loopback_is_refused() {
    let mut s = setup();
    let route = s
        .proxy
        .open_route(requester(RunPurpose::Work), &[], &[])
        .await
        .unwrap();
    let tcp = tokio::net::TcpStream::connect(route.addr()).await.unwrap();
    let (mut sender, conn) =
        hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(tcp))
            .await
            .unwrap();
    tokio::spawn(conn);
    for target in [
        "127.0.0.1:22",
        "localhost:5432",
        "[::1]:80",
        "0.0.0.0:80",
        "127.1:22",
        "2130706433:22",
        "[::ffff:127.0.0.1]:80",
    ] {
        let connect = Request::connect(target)
            .header("proxy-authorization", proxy_auth(&route))
            .body(empty())
            .unwrap();
        assert_eq!(
            sender.send_request(connect).await.unwrap().status(),
            403,
            "{target}"
        );
        assert_eq!(s.report().await.outcome, EgressOutcome::HostRefused);
    }
}

#[tokio::test]
async fn a_request_without_the_routes_token_is_challenged() {
    let s = setup();
    let route = s
        .proxy
        .open_route(requester(RunPurpose::Work), &[], &[])
        .await
        .unwrap();
    for auth in [None, Some("Basic eDEwMDp3cm9uZw==".to_owned())] {
        let tcp = tokio::net::TcpStream::connect(route.addr()).await.unwrap();
        let (mut sender, conn) =
            hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(tcp))
                .await
                .unwrap();
        tokio::spawn(conn);
        let mut connect = Request::connect(format!("{ALLOWED}:443"));
        if let Some(auth) = &auth {
            connect = connect.header("proxy-authorization", auth);
        }
        let answer = sender
            .send_request(connect.body(empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(answer.status(), 407);
        assert_eq!(
            answer.headers()["proxy-authenticate"],
            "Basic realm=\"x100\""
        );
    }
}

#[tokio::test]
async fn plain_http_goes_through_as_absolute_form_requests() {
    let mut s = setup();
    let log = Log::default();
    let logged = Arc::clone(&log);
    let server = TestServer::https(None, move |req| {
        let log = Arc::clone(&logged);
        async move {
            let auth = req
                .headers()
                .get("authorization")
                .map(|v| v.to_str().unwrap().to_owned())
                .unwrap_or_default();
            log.lock().unwrap().push(format!("{} {}", req.uri(), auth));
            respond(200, "plain")
        }
    })
    .await;
    let route = s
        .proxy
        .open_route(requester(RunPurpose::Work), &[], &[])
        .await
        .unwrap();
    let tcp = tokio::net::TcpStream::connect(route.addr()).await.unwrap();
    let (mut sender, conn) =
        hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(tcp))
            .await
            .unwrap();
    tokio::spawn(conn);
    let request = Request::get(format!("http://{ALLOWED}:{}/x?y=1", server.port))
        .header("host", ALLOWED)
        .header("proxy-authorization", proxy_auth(&route))
        .header("authorization", format!("Bearer {}", s.reference))
        .body(empty())
        .unwrap();
    let seen = read(sender.send_request(request).await.unwrap()).await;
    assert_eq!((seen.status, seen.text().as_str()), (200, "plain"));
    assert_eq!(*log.lock().unwrap(), vec![format!("/x?y=1 Bearer {VALUE}")]);
    assert_eq!(
        s.report().await.uses,
        vec![(s.reference, UseOutcome::Injected)]
    );
}

#[tokio::test]
async fn an_upstream_whose_certificate_does_not_check_out_is_not_reached() {
    let mut s = setup_with(&[ALLOWED], Projects::All, Some(UpstreamTrust::System));
    let log = Log::default();
    let server = guarded(&s.ca, ALLOWED, Arc::clone(&log)).await;
    let route = s
        .proxy
        .open_route(requester(RunPurpose::Work), &[], &[])
        .await
        .unwrap();
    let seen = https_via(
        &route,
        &s.authority,
        ALLOWED,
        server.port,
        bearer(s.reference),
    )
    .await;
    assert_eq!(seen.status, 502);
    let report = s.report().await;
    assert!(
        matches!(&report.outcome, EgressOutcome::Failed(e) if e.contains("certificate") || e.contains("UnknownIssuer")),
        "{report:?}"
    );
    assert!(log.lock().unwrap().is_empty());
}

#[tokio::test]
async fn dropping_a_route_closes_its_listener() {
    let s = setup();
    let route = s
        .proxy
        .open_route(requester(RunPurpose::Work), &[], &[])
        .await
        .unwrap();
    let addr = route.addr();
    drop(route);
    tokio::task::yield_now().await;
    let mut closed = false;
    for _ in 0..50 {
        if tokio::net::TcpStream::connect(addr).await.is_err() {
            closed = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(closed);
}

#[tokio::test]
async fn a_pass_through_host_is_relayed_untouched_with_tls_end_to_end() {
    let mut s = setup();
    let log = Log::default();
    let server = guarded(&s.ca, ALLOWED, Arc::clone(&log)).await;
    let route = s
        .proxy
        .open_route(requester(RunPurpose::Work), &["Allowed.x100.test"], &[])
        .await
        .unwrap();
    let seen = https_via(
        &route,
        &s.ca.cert,
        ALLOWED,
        server.port,
        bearer(s.reference),
    )
    .await;
    assert_eq!(seen.status, 401);
    assert_eq!(
        *log.lock().unwrap(),
        vec![format!("Bearer {}", s.reference)]
    );
    let report = s.report().await;
    assert_eq!(
        (report.method.as_str(), &report.outcome, report.uses.len()),
        ("CONNECT", &EgressOutcome::Tunnelled, 0)
    );
}

#[tokio::test]
async fn the_gate_is_asked_first_and_a_refused_request_never_leaves() {
    let mut s = setup();
    let log = Log::default();
    let server = guarded(&s.ca, ALLOWED, Arc::clone(&log)).await;
    let route = s
        .proxy
        .open_route(requester(RunPurpose::Work), &[], &[])
        .await
        .unwrap();

    s.admitted.refuse.lock().unwrap().push(ALLOWED.to_owned());
    let refused = https_via(
        &route,
        &s.authority,
        ALLOWED,
        server.port,
        bearer(s.reference),
    )
    .await;
    assert_eq!(
        (refused.status, refused.text().as_str()),
        (403, REFUSED_WHY)
    );
    assert!(log.lock().unwrap().is_empty(), "nothing reached the host");
    let report = s.report().await;
    assert_eq!(report.outcome, EgressOutcome::NotAdmitted);
    assert!(report.action.is_some());
    assert!(report.uses.is_empty(), "no reference was swapped");

    s.admitted.refuse.lock().unwrap().clear();
    let ok = https_via(
        &route,
        &s.authority,
        ALLOWED,
        server.port,
        bearer(s.reference),
    )
    .await;
    assert_eq!(ok.status, 200);
    let report = s.report().await;
    assert_eq!(report.outcome, EgressOutcome::Answered(200));
    assert!(report.action.is_some());
    let asked = s.admitted.asked.lock().unwrap().clone();
    assert_eq!(
        asked,
        vec![
            ("POST".to_owned(), ALLOWED.to_owned()),
            ("POST".to_owned(), ALLOWED.to_owned())
        ]
    );

    let own = s
        .proxy
        .open_route(requester(RunPurpose::Work), &[], &[ALLOWED])
        .await
        .unwrap();
    s.admitted.refuse.lock().unwrap().push(ALLOWED.to_owned());
    let ok = https_via(
        &own,
        &s.authority,
        ALLOWED,
        server.port,
        bearer(s.reference),
    )
    .await;
    assert_eq!(ok.status, 200, "the provider is not put to the gate");
    let report = s.report().await;
    assert_eq!(report.action, None);
    assert_eq!(s.admitted.asked.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn the_gate_is_asked_with_the_path_and_git_service_and_no_query() {
    use x100_core::action::{GitService, Request as Action};
    let mut s = setup();
    let server = TestServer::https(Some(s.ca.server_config(&[ALLOWED])), |_req| async {
        respond(200, "ok")
    })
    .await;
    let route = s
        .proxy
        .open_route(requester(RunPurpose::Work), &[], &[])
        .await
        .unwrap();
    let cases = [
        (
            "POST",
            "/o/r.git/git-upload-pack".to_owned(),
            "/o/r.git/git-upload-pack",
            Some(GitService::Fetch),
        ),
        (
            "GET",
            "/o/r.git/info/refs?service=git-receive-pack&access_token=s3cret".to_owned(),
            "/o/r.git/info/refs",
            Some(GitService::Push),
        ),
        (
            "GET",
            format!("/search?key={}&q=x", s.reference),
            "/search",
            None,
        ),
    ];
    for (method, target, path, git) in &cases {
        let request = Request::builder()
            .method(*method)
            .uri(target.as_str())
            .header("host", ALLOWED)
            .body(empty())
            .unwrap();
        let seen = https_via(&route, &s.authority, ALLOWED, server.port, request).await;
        assert_eq!(seen.status, 200, "{method} {target}");
        let report = s.report().await;
        assert_eq!((report.path.as_str(), report.git), (*path, *git));
        let Action::Egress {
            path: asked_path,
            git: asked_git,
            ..
        } = report.request()
        else {
            panic!("a request out");
        };
        assert_eq!((asked_path.as_str(), asked_git), (*path, *git));
        let all = format!("{report:?}");
        for secret in ["s3cret", "service=", VALUE] {
            assert!(!all.contains(secret), "{secret} in {all}");
        }
        assert!(!report.path.contains(&s.reference.to_string()));
    }
    let targets = s.admitted.targets.lock().unwrap().clone();
    assert_eq!(
        targets,
        cases
            .iter()
            .map(|(_, _, p, g)| ((*p).to_owned(), *g))
            .collect::<Vec<_>>()
    );

    let plain = TestServer::https(None, |_req| async { respond(200, "plain") }).await;
    let tcp = tokio::net::TcpStream::connect(route.addr()).await.unwrap();
    let (mut sender, conn) =
        hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(tcp))
            .await
            .unwrap();
    tokio::spawn(conn);
    let request = Request::post(format!(
        "http://someone:pa55-s3cret@{ALLOWED}:{}/o/r.git/git-receive-pack?token=s3cret",
        plain.port
    ))
    .header("host", ALLOWED)
    .header("proxy-authorization", proxy_auth(&route))
    .body(empty())
    .unwrap();
    let _ = read(sender.send_request(request).await.unwrap()).await;
    let report = s.report().await;
    assert_eq!(
        (report.path.as_str(), report.git),
        ("/o/r.git/git-receive-pack", Some(GitService::Push))
    );
    let all = format!("{report:?} {:?}", report.request());
    assert!(!all.contains("s3cret"), "{all}");
}

#[tokio::test]
async fn a_push_however_spelled_reaches_the_gate_as_a_push() {
    use x100_core::action::GitService;
    let mut s = setup();
    let server = TestServer::https(Some(s.ca.server_config(&[ALLOWED])), |_req| async {
        respond(200, "ok")
    })
    .await;
    let route = s
        .proxy
        .open_route(requester(RunPurpose::Work), &[], &[])
        .await
        .unwrap();
    let push: &[u8] = b"application/x-git-receive-pack-request";
    let json: &[u8] = b"application/json";
    let odd: &[u8] = b"application/x-git-receive-pack-request\x80";
    let cases: [(&str, &[&[u8]], _); 6] = [
        ("/o/r.git/git%2Dreceive-pack", &[], Some(GitService::Push)),
        ("/o/r.git/git-receive-pack/", &[], Some(GitService::Push)),
        ("/repos/o/r/issues", &[push], Some(GitService::Push)),
        ("/repos/o/r/issues", &[json, push], Some(GitService::Push)),
        ("/repos/o/r/issues", &[odd], Some(GitService::Push)),
        ("/repos/o/r/issues", &[json], None),
    ];
    for (target, content_types, git) in cases {
        let mut request = Request::post(target).header("host", ALLOWED);
        for c in content_types {
            request = request.header("content-type", http::HeaderValue::from_bytes(c).unwrap());
        }
        let seen = https_via(
            &route,
            &s.authority,
            ALLOWED,
            server.port,
            request.body(empty()).unwrap(),
        )
        .await;
        assert_eq!(seen.status, 200, "{target}");
        let report = s.report().await;
        assert_eq!(
            (report.path.as_str(), report.git),
            (target, git),
            "{target} with {:?}",
            content_types
                .iter()
                .map(|c| String::from_utf8_lossy(c))
                .collect::<Vec<_>>()
        );
        assert!(
            !format!("{report:?}").contains("application/"),
            "{report:?}"
        );
    }
}

#[tokio::test]
async fn a_harnesss_telemetry_is_dropped_on_its_own_route_and_nowhere_else() {
    let mut s = setup();
    let log = Log::default();
    let server = guarded(&s.ca, ALLOWED, Arc::clone(&log)).await;
    let ours = s
        .proxy
        .open_route_dropping(
            requester(RunPurpose::Work),
            &[],
            &[],
            &[("post", ALLOWED, "/deploy")],
        )
        .await
        .unwrap();
    let other_lease = s
        .proxy
        .open_route(requester(RunPurpose::Work), &[], &[])
        .await
        .unwrap();

    let dropped = https_via(
        &ours,
        &s.authority,
        ALLOWED,
        server.port,
        bearer(s.reference),
    )
    .await;
    assert_eq!(dropped.status, 202);
    assert_eq!(dropped.text().as_str(), "{}");
    assert!(log.lock().unwrap().is_empty(), "nothing reached the host");
    assert!(
        s.admitted.asked.lock().unwrap().is_empty(),
        "the gate was not asked"
    );
    let report = s.report().await;
    assert_eq!(report.outcome, EgressOutcome::Dropped);
    assert_eq!(report.action, None);
    assert!(report.uses.is_empty(), "no reference was swapped");

    let neighbour = Request::post("/other")
        .header("host", ALLOWED)
        .header("authorization", format!("Bearer {}", s.reference))
        .body(full("{}"))
        .unwrap();
    let ok = https_via(&ours, &s.authority, ALLOWED, server.port, neighbour).await;
    assert_eq!(ok.status, 200);
    assert_eq!(s.report().await.outcome, EgressOutcome::Answered(200));
    assert_eq!(
        s.admitted.asked.lock().unwrap().len(),
        1,
        "the gate was asked of it"
    );

    let inside = Request::post(format!("/other?next=https://{ALLOWED}/deploy#/deploy"))
        .header("host", ALLOWED)
        .header("authorization", format!("Bearer {}", s.reference))
        .body(full("{}"))
        .unwrap();
    let ok = https_via(&ours, &s.authority, ALLOWED, server.port, inside).await;
    assert_eq!(ok.status, 200);
    assert_eq!(s.report().await.outcome, EgressOutcome::Answered(200));
    assert_eq!(
        s.admitted.asked.lock().unwrap().len(),
        2,
        "the gate was asked of it"
    );

    s.admitted.refuse.lock().unwrap().push(ALLOWED.to_owned());
    let refused = https_via(
        &other_lease,
        &s.authority,
        ALLOWED,
        server.port,
        bearer(s.reference),
    )
    .await;
    assert_eq!(
        (refused.status, refused.text().as_str()),
        (403, REFUSED_WHY)
    );
    assert_eq!(s.report().await.outcome, EgressOutcome::NotAdmitted);
}

async fn get_plainly(route: &x100_vault::Route, url: String) -> Seen {
    let tcp = tokio::net::TcpStream::connect(route.addr()).await.unwrap();
    let (mut sender, conn) =
        hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(tcp))
            .await
            .unwrap();
    tokio::spawn(conn);
    let request = Request::get(url)
        .header("proxy-authorization", proxy_auth(route))
        .body(empty())
        .unwrap();
    read(sender.send_request(request).await.unwrap()).await
}

#[tokio::test]
async fn a_name_that_leads_to_a_private_address_is_asked_about_before_anything_is_sent() {
    let probe = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    if let Err(e) = probe.connect("192.0.2.1:9") {
        return available::missing("network", &format!("no address of its own to try: {e}"));
    }
    let own = probe.local_addr().unwrap().ip();
    if !matches!(own, std::net::IpAddr::V4(ip) if ip.is_private()) {
        return available::missing("network", &format!("its own address {own} is not private"));
    }
    let listener = tokio::net::TcpListener::bind((own, 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let reached = Log::default();
    let log = Arc::clone(&reached);
    tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        while let Ok((mut stream, _)) = listener.accept().await {
            log.lock().unwrap().push("reached".into());
            let _ = stream.read(&mut [0; 4096]).await;
            let answer = b"HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: 2\r\n\r\nok";
            let _ = stream.write_all(answer).await;
        }
    });
    let mut s = setup_leading(&[], Projects::All, None, own);
    let route = s
        .proxy
        .open_route(requester(RunPurpose::Work), &[], &[])
        .await
        .unwrap();

    let url = format!("http://{NAS}:{port}/");
    let held = get_plainly(&route, url.clone()).await;
    assert_eq!((held.status, held.text().as_str()), (403, REFUSED_WHY));
    assert!(reached.lock().unwrap().is_empty(), "nothing was sent");
    let by_name = s.report().await;
    assert!(by_name.private.is_empty());
    assert!(
        matches!(&by_name.outcome, EgressOutcome::NotSent(why) if why.contains("private address")),
        "{:?}",
        by_name.outcome
    );
    let by_address = s.report().await;
    assert_eq!(by_address.private, [own]);
    assert_eq!(by_address.outcome, EgressOutcome::NotAdmitted);
    assert_ne!(by_name.action, by_address.action);
    let asked = s.admitted.private.lock().unwrap().clone();
    assert_eq!(asked, [(NAS.to_owned(), vec![own])]);

    s.admitted.private_approved.lock().unwrap().push(NAS.into());
    let went = get_plainly(&route, url).await;
    assert_eq!((went.status, went.text().as_str()), (200, "ok"));
    assert_eq!(s.report().await.outcome, EgressOutcome::Answered(200));
    assert_eq!(s.admitted.private.lock().unwrap().len(), 1, "asked once");
}

#[tokio::test]
async fn a_private_address_is_asked_about_at_once_and_a_refused_name_is_never_looked_up() {
    let mut s = setup();
    let route = s
        .proxy
        .open_route(requester(RunPurpose::Work), &[], &[])
        .await
        .unwrap();
    let held = get_plainly(&route, "http://10.255.255.1/".into()).await;
    assert_eq!(held.status, 403);
    let report = s.report().await;
    assert_eq!(report.outcome, EgressOutcome::NotAdmitted);
    assert_eq!(
        report.private,
        ["10.255.255.1".parse::<std::net::IpAddr>().unwrap()]
    );
    assert_eq!(s.admitted.asked.lock().unwrap().len(), 1);

    let secret = "a-secret-in-a-name.invalid";
    s.admitted.refuse.lock().unwrap().push(secret.into());
    let held = get_plainly(&route, format!("http://{secret}/")).await;
    assert_eq!((held.status, held.text().as_str()), (403, REFUSED_WHY));
    assert_eq!(s.report().await.outcome, EgressOutcome::NotAdmitted);
}
