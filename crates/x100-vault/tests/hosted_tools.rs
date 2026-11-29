//! A Gemini request through the proxy carries only the tools x100's drivers declare themselves.
//! Google runs every other tool off the machine, past the gate: `urlContext` fetches any address
//! the model names, which can carry the project's data out (PRD-87). The proxy refuses such a
//! request before anything of it goes out, and refuses a body it cannot read.

mod common;

use std::sync::{Arc, Mutex};

use bytes::Bytes;
use common::*;
use http::Request;
use http_body_util::BodyExt;
use x100_core::credential::Projects;
use x100_core::driver::Purpose;
use x100_vault::EgressOutcome;

/// Every body the provider received, after the key it was sent with.
type Received = Arc<Mutex<Vec<String>>>;

async fn provider(s: &Setup, seen: Received) -> TestServer {
    TestServer::https(
        Some(s.ca.server_config(&[PROVIDER])),
        move |req: Request<hyper::body::Incoming>| {
            let seen = Arc::clone(&seen);
            async move {
                let key = req
                    .headers()
                    .get("x-goog-api-key")
                    .map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned())
                    .unwrap_or_default();
                let body = req.into_body().collect().await.unwrap().to_bytes();
                seen.lock()
                    .unwrap()
                    .push(format!("{key} {}", String::from_utf8_lossy(&body)));
                respond(200, "{\"candidates\":[]}")
            }
        },
    )
    .await
}

fn call(s: &Setup, path: &str, body: TestBody) -> Request<TestBody> {
    Request::post(path)
        .header("host", PROVIDER)
        .header("content-type", "application/json")
        .header("x-goog-api-key", s.reference.to_string())
        .body(body)
        .unwrap()
}

fn with_tools(tools: &str) -> String {
    format!(
        "{{\"contents\":[{{\"role\":\"user\",\"parts\":[{{\"text\":\"hi\"}}]}}],\"tools\":{tools}}}"
    )
}

const PATHS: &[&str] = &[
    "/v1beta/models/gemini-3.1-flash-lite-preview:generateContent",
    "/v1beta/models/gemini-3.8-flash:streamGenerateContent?alt=sse",
    "/v1/models/gemini-3.8-flash:generateContent",
    "/v1/models/gemini-3.8-flash:streamGenerateContent?alt=sse",
];

/// Google's hosted tools, each in both spellings its JSON parser takes.
const HOSTED: &[(&str, &str)] = &[
    ("googleSearch", "google_search"),
    ("googleSearchRetrieval", "google_search_retrieval"),
    ("urlContext", "url_context"),
    ("googleMaps", "google_maps"),
    ("fileSearch", "file_search"),
    ("enterpriseWebSearch", "enterprise_web_search"),
    ("computerUse", "computer_use"),
    ("codeExecution", "code_execution"),
];

#[tokio::test]
async fn a_gemini_request_with_a_hosted_tool_is_refused_and_nothing_of_it_goes_out() {
    let mut s = setup_with(&[PROVIDER], Projects::All, None);
    let seen = Received::default();
    let upstream = provider(&s, Arc::clone(&seen)).await;
    let route = s
        .proxy
        .open_route(requester(Purpose::Work), &[], &[PROVIDER])
        .await
        .unwrap();
    for (camel, snake) in HOSTED {
        for tool in [camel, snake] {
            for path in PATHS {
                // Alone, and beside the drivers' own declarations, which do not make it pass.
                for tools in [
                    format!("[{{\"{tool}\":{{}}}}]"),
                    format!("[{{\"functionDeclarations\":[]}},{{\"{tool}\":{{}}}}]"),
                    format!("[{{\"functionDeclarations\":[],\"{tool}\":{{}}}}]"),
                ] {
                    let request = call(&s, path, full(with_tools(&tools)));
                    let answer =
                        https_via(&route, &s.authority, PROVIDER, upstream.port, request).await;
                    assert_eq!(answer.status, 403, "{path} {tools}: {}", answer.text());
                    assert!(answer.text().contains(tool), "{path}: {}", answer.text());
                    let report = s.report().await;
                    assert!(
                        matches!(&report.outcome, EgressOutcome::Refused(why) if why.contains(tool)),
                        "{report:?}"
                    );
                    assert!(report.uses.is_empty(), "no credential was used: {report:?}");
                    assert!(
                        !format!("{report:?}").contains(VALUE) && !answer.text().contains(VALUE),
                        "the key is named nowhere"
                    );
                }
            }
        }
    }
    assert_eq!(*seen.lock().unwrap(), Vec::<String>::new());
}

#[tokio::test]
async fn a_gemini_request_with_only_the_drivers_own_tools_goes_out_with_the_key() {
    let mut s = setup_with(&[PROVIDER], Projects::All, None);
    let seen = Received::default();
    let upstream = provider(&s, Arc::clone(&seen)).await;
    let route = s
        .proxy
        .open_route(requester(Purpose::Work), &[], &[PROVIDER])
        .await
        .unwrap();
    let declared = "[{\"name\":\"write_file\",\"description\":\"\",\"parameters\":{}}]";
    let bodies = [
        with_tools(&format!("[{{\"functionDeclarations\":{declared}}}]")),
        with_tools(&format!("[{{\"function_declarations\":{declared}}}]")),
        with_tools("[]"),
        "{\"contents\":[]}".to_owned(),
    ];
    let mut n = 0;
    for path in PATHS {
        for body in &bodies {
            let request = call(&s, path, full(body.clone()));
            let answer = https_via(&route, &s.authority, PROVIDER, upstream.port, request).await;
            assert_eq!(answer.status, 200, "{path} {body}: {}", answer.text());
            assert_eq!(s.report().await.outcome, EgressOutcome::Answered(200));
            n += 1;
        }
    }
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), n);
    assert!(
        seen.iter()
            .all(|b| b.starts_with(&format!("{VALUE} {{\"contents\""))),
        "{seen:?}"
    );
}

#[tokio::test]
async fn a_gemini_request_the_proxy_cannot_read_is_refused() {
    let mut s = setup_with(&[PROVIDER], Projects::All, None);
    let seen = Received::default();
    let upstream = provider(&s, Arc::clone(&seen)).await;
    let route = s
        .proxy
        .open_route(requester(Purpose::Work), &[], &[PROVIDER])
        .await
        .unwrap();
    let path = PATHS[0];
    let mut refused = Vec::new();

    // Compressed: the tools inside cannot be read.
    let mut gzipped = call(&s, path, full(with_tools("[{\"urlContext\":{}}]")));
    gzipped
        .headers_mut()
        .insert("content-encoding", "gzip".parse().unwrap());
    refused.push(("compressed", gzipped));
    // Not JSON, or tools that are not a list of objects.
    refused.push(("not JSON", call(&s, path, full("tools: googleSearch"))));
    refused.push((
        "tools not a list",
        call(&s, path, full("{\"tools\":{\"googleSearch\":{}}}")),
    ));
    refused.push((
        "a tool not an object",
        call(&s, path, full("{\"tools\":[\"googleSearch\"]}")),
    ));
    // A batch or a live session, whose tools are not read here.
    refused.push((
        "a batch",
        call(
            &s,
            "/v1beta/models/gemini-3.8-flash:batchGenerateContent",
            full("{}"),
        ),
    ));
    // Chunked past what the proxy reads whole.
    let (tx, rx) = tokio::sync::mpsc::channel(8);
    tokio::spawn(async move {
        let chunk = Bytes::from(vec![b' '; 1 << 20]);
        for _ in 0..5 {
            if tx.send(chunk.clone()).await.is_err() {
                return;
            }
        }
    });
    refused.push((
        "chunked past the limit",
        call(&s, path, ChannelBody(rx).boxed()),
    ));

    for (what, request) in refused {
        let answer = https_via(&route, &s.authority, PROVIDER, upstream.port, request).await;
        assert_eq!(answer.status, 403, "{what}: {}", answer.text());
        let report = s.report().await;
        assert!(
            matches!(report.outcome, EgressOutcome::Refused(_)),
            "{what}: {report:?}"
        );
    }
    assert_eq!(*seen.lock().unwrap(), Vec::<String>::new());
}
