mod common;
mod standin;

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use common::{DaemonProc, Env, WAIT, seed_request};
use http::{Request as HttpRequest, Response, header};
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use x100_client::Client;
use x100_core::action::{ActionState, Decision, Request};
use x100_core::credential::{CredentialScope, Projects};
use x100_core::environment::http::{
    AuthHeaderTemplate, DigestCoverage, HttpCapability, HttpCredentialUse, HttpEvidence, HttpStatus,
};
use x100_core::id::{ActionId, EnvironmentId, MessageId, ProjectId};
use x100_core::thread::{ItemBody as Item, Step};
use x100_core::time::Timestamp;
use x100_proto::{
    AddCredential, CreateProject, DecideAction, ReconcileEnvironmentHttp, Secret, SetClock,
    SetEnvironmentHttp,
};

const HOST: &str = "env-http.x100.test";
const FIXED: u128 = 232;
const T0: u64 = 1_794_387_600_000;
const VALUE: &str = "test-environment-auth-74853+xyz/";
const PRIVATE: &str = "production-private-value";

const SCRIPT: &str = r#"
[harness]
name = "fake-environments"

[[model]]
model = "fake-one"
context_window = 200000
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "SETUP ENV HTTP" }
steps = [
  { call = { task = { raise = { title = "Check the environment HTTP capability", ask = "Check the environment HTTP capability.", attachments = [], specs = ["specs/request.md#request"] } } }, save = "setup" },
]

[[turn]]
when = { input_contains = "REGISTER API ENVIRONMENTS" }
steps = [
  { call = { upsert_environment = { id = "env_00000000000000000000000079", name = "Development API", kind = { local = {} }, purpose = "development", status = "active" } } },
  { call = { upsert_environment = { id = "env_00000000000000000000000078", name = "Production API", kind = { local = {} }, purpose = "production", status = "active" } } },
]

[[turn]]
when = { input_contains = "DISCOVER HTTP" }
repeat = true
steps = [{ call = { environments = {} } }]

[[turn]]
when = { input_contains = "TEST DEVELOPMENT REQUESTS" }
steps = [
  { call = { env_http = { environment = "env_00000000000000000000000079", method = "POST", path = "/api/name", query = { label = "two words&more" }, body = { name = "Fernleaf" } } } },
  { call = { env_http = { environment = "env_00000000000000000000000079", method = "GET", path = "/api-sibling" } } },
  { call = { env_http = { environment = "env_00000000000000000000000079", method = "GET", path = "/api/%2e%2e/private" } } },
  { call = { env_http = { environment = "env_00000000000000000000000079", method = "GET", path = "/api/name", headers = { Host = "elsewhere.invalid" } } } },
  { call = { env_http = { environment = "env_00000000000000000000000079", method = "GET", path = "/api/redirect" } } },
]

[[turn]]
when = { input_contains = "TRY HTTP OPERATION" }
repeat = true
steps = [
  { call = { env_http = { environment = "{{input:Env}}", operation_id = "{{input:Operation}}", method = "POST", path = "{{input:Path}}", query = { password = "query-password-test", force = "true" }, headers = { "accept-language" = "en" }, body = { name = "{{input:Name}}", password = "body-password-test", options = { confirm = true, token = "nested-token-test" } } } } },
]

[[turn]]
when = { input_contains = "Current task:" }
repeat = true
steps = [{ call = { wait = { task = "{{input:Current task}}", progress = { note = "Waiting for the next HTTP check." } } } }]

[[turn]]
repeat = true
steps = [{ text = "ready" }]
"#;

struct Server {
    port: u16,
    task: tokio::task::JoinHandle<()>,
}

impl Server {
    async fn start<F, Fut>(tls: Option<tokio_rustls::TlsAcceptor>, serve: F) -> Self
    where
        F: Fn(HttpRequest<Incoming>) -> Fut + Clone + Send + Sync + 'static,
        Fut: Future<Output = Response<Full<Bytes>>> + Send + 'static,
    {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let task = tokio::spawn(async move {
            let mut connections = tokio::task::JoinSet::new();
            while let Ok((stream, _)) = listener.accept().await {
                let serve = serve.clone();
                let tls = tls.clone();
                connections.spawn(async move {
                    let serve = service_fn(move |request| {
                        let serve = serve.clone();
                        async move { Ok::<_, std::convert::Infallible>(serve(request).await) }
                    });
                    let builder = hyper::server::conn::http1::Builder::new();
                    if let Some(tls) = tls {
                        if let Ok(stream) = tls.accept(stream).await {
                            let _ = builder.serve_connection(TokioIo::new(stream), serve).await;
                        }
                    } else {
                        let _ = builder.serve_connection(TokioIo::new(stream), serve).await;
                    }
                });
            }
        });
        Self { port, task }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn respond(status: u16, body: impl Into<Bytes>) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .body(Full::new(body.into()))
        .unwrap()
}

async fn body_of(request: HttpRequest<Incoming>) -> (http::request::Parts, Bytes) {
    let (parts, body) = request.into_parts();
    (parts, body.collect().await.unwrap().to_bytes())
}

type Seen = Arc<Mutex<Vec<(String, bool, Value)>>>;

fn spawn(env: &Env, pem: &std::path::Path, ports: &[&str], now: u64) -> DaemonProc {
    let mut args = env.daemon_args(std::path::Path::new(env!(
        "CARGO_BIN_EXE_x100d-fake-harness"
    )));
    args.extend(["--fake-clock".into(), now.to_string().into()]);
    DaemonProc::spawn_adding(
        args,
        &[
            (x100d::PROXY_RESOLVE_ENV, ports.join(",")),
            (x100d::PROXY_UPSTREAM_CA_ENV, pem.display().to_string()),
        ],
    )
}

fn config(base_url: String) -> HttpCapability {
    HttpCapability {
        base_url,
        allowed_paths: Some(vec!["/api".into()]),
        allowed_addresses: BTreeSet::from(["127.0.0.1".parse().unwrap()]),
        allowed_response_headers: BTreeSet::from(["x-request-id".into()]),
        approved_request_fields: BTreeSet::from(["name".into()]),
        approved_response_fields: BTreeSet::from(["public".into()]),
        ..Default::default()
    }
}

async fn set(
    client: &Client,
    project: ProjectId,
    environment: EnvironmentId,
    capability: HttpCapability,
) {
    client
        .request(SetEnvironmentHttp {
            project,
            environment,
            expected_revision: None,
            capability: Some(capability),
        })
        .await
        .unwrap();
}

async fn say(client: &Client, project: ProjectId, message: &str) {
    client
        .send_chat(project, message, vec![], None)
        .await
        .unwrap();
}

async fn operation(
    client: &Client,
    project: ProjectId,
    env: EnvironmentId,
    id: u128,
    name: &str,
    path: &str,
) -> ActionId {
    operation_said(client, project, env, id, name, path).await.0
}

async fn operation_said(
    client: &Client,
    project: ProjectId,
    env: EnvironmentId,
    id: u128,
    name: &str,
    path: &str,
) -> (ActionId, MessageId) {
    let operation = ActionId::from_u128(id);
    let message = client
        .send_chat(
            project,
            format!(
                "TRY HTTP OPERATION\nEnv: {env}\nOperation: {operation}\nPath: {path}\nName: {name}"
            ),
            vec![],
            None,
        )
        .await
        .unwrap();
    (operation, message)
}

async fn handled(client: &Client, project: ProjectId, message: MessageId) {
    let agent = common::caught_up(client, project)
        .await
        .project()
        .unwrap()
        .lead;
    tokio::time::timeout(WAIT, async {
        loop {
            let entries = x100_client::thread_view::read_agent_items(client, project, agent)
                .await
                .unwrap();
            let read = entries.iter().any(|entry| {
                matches!(&entry.body, Item::Input { text, .. } if text.contains(&message.to_string()))
            });
            if read && !common::working(&common::caught_up(client, project).await) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the lead read the message and finished its turn");
}

async fn until<T>(
    client: &Client,
    project: ProjectId,
    description: &str,
    predicate: impl Fn(&x100_core::fold::ProjectState) -> Option<T>,
) -> T {
    tokio::time::timeout(
        Duration::from_secs(90),
        common::until(client, project, description, predicate),
    )
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {description}"))
}

async fn replied(client: &Client, project: ProjectId, id: ActionId, status: &str) {
    let state = common::caught_up(client, project).await;
    let agent = state.project().unwrap().lead;
    tokio::time::timeout(WAIT, async {
        loop {
            let entries = x100_client::thread_view::read_agent_items(client, project, agent)
                .await
                .unwrap();
            if entries.iter().any(|entry| {
                let Item::ToolResult { output, .. } = &entry.body else {
                    return false;
                };
                serde_json::from_str::<Value>(output).is_ok_and(|reply| {
                    reply["operation_id"] == id.to_string() && reply["status"] == status
                })
            }) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the agent read the duplicate operation's recorded result");
}

async fn state(client: &Client, project: ProjectId, id: ActionId, status: ActionState) {
    until(client, project, "HTTP action state", |p| {
        (p.action(id)?.state == status).then_some(())
    })
    .await;
}

async fn evidence(client: &Client, project: ProjectId, id: ActionId) -> HttpEvidence {
    until(client, project, &format!("HTTP evidence for {id}"), |p| {
        p.http_evidence(id).cloned()
    })
    .await
}

async fn approve(
    client: &Client,
    project: ProjectId,
    action: ActionId,
) -> Result<x100_proto::Done, x100_client::ClientError> {
    client
        .request(DecideAction {
            project,
            action,
            decision: Decision::Approved,
        })
        .await
}

async fn prepared_project(client: &Client, folder: Option<String>) -> ProjectId {
    let project = client
        .request(CreateProject {
            source: match folder {
                Some(path) => x100_proto::ProjectSource::Local { path, name: None },
                None => x100_proto::ProjectSource::New {
                    name: "Environment HTTP".into(),
                },
            },
            settings: None,
        })
        .await
        .unwrap()
        .project;
    seed_request(client, project).await;
    say(client, project, "SETUP ENV HTTP").await;
    until(
        client,
        project,
        "the project lead has an active task",
        |p| {
            let project_lead = p.project()?.lead;
            p.current_task(project_lead)
                .filter(|t| matches!(t.state, x100_core::task::TaskState::InProgress(_)))
                .map(|_| ())
        },
    )
    .await;
    say(client, project, "REGISTER API ENVIRONMENTS").await;
    let production = EnvironmentId::from_u128(FIXED);
    until(client, project, "production environment", |p| {
        p.environment(production).map(|_| ())
    })
    .await;
    project
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn environment_operations_are_scoped_approved_disclosed_and_recovered() {
    let env = Env::new();
    std::fs::write(env.scripts.join("fake.toml"), SCRIPT).unwrap();
    let pem = env.dir.path().join("test-ca.pem");
    let tls = standin::tls(&pem, vec![HOST.into()]);
    let redirected: Arc<Mutex<u32>> = Arc::default();
    let second = Server::start(None, {
        let seen = Arc::clone(&redirected);
        move |_| {
            let seen = Arc::clone(&seen);
            async move {
                *seen.lock().unwrap() += 1;
                respond(200, "redirect followed")
            }
        }
    })
    .await;
    let redirect = format!("http://127.0.0.1:{}/private", second.port);
    let dev_seen: Seen = Arc::default();
    let dev = Server::start(None, {
        let seen = Arc::clone(&dev_seen);
        move |req| {
            let seen = Arc::clone(&seen);
            let redirect = redirect.clone();
            async move {
                let (parts, body) = body_of(req).await;
                let auth = parts
                    .headers
                    .get(header::AUTHORIZATION)
                    .is_some_and(|value| value == format!("Bearer {VALUE}").as_str());
                seen.lock().unwrap().push((
                    parts.uri.to_string(),
                    auth,
                    serde_json::from_slice(&body).unwrap_or(Value::Null),
                ));
                if parts.uri.path() == "/api/redirect" {
                    let mut response = respond(302, "redirect");
                    response
                        .headers_mut()
                        .insert(header::LOCATION, redirect.parse().unwrap());
                    return response;
                }
                let mut response =
                    respond(200, format!("{}{VALUE}tail", "x".repeat((16 << 10) - 4)));
                response
                    .headers_mut()
                    .insert("x-request-id", VALUE.parse().unwrap());
                response
                    .headers_mut()
                    .insert(header::SET_COOKIE, "test-cookie=private".parse().unwrap());
                response
            }
        }
    })
    .await;
    let prod_seen: Seen = Arc::default();
    let prod = Server::start(Some(tls), {
        let seen = Arc::clone(&prod_seen);
        move |req| {
            let seen = Arc::clone(&seen);
            async move {
                let (parts, body) = body_of(req).await;
                seen.lock().unwrap().push((
                    parts.uri.to_string(),
                    false,
                    serde_json::from_slice(&body).unwrap(),
                ));
                if parts.uri.path() == "/api/crash" {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
                let mut response = respond(
                    200,
                    json!({"public":"updated", "private":PRIVATE}).to_string(),
                );
                response
                    .headers_mut()
                    .insert("x-request-id", "trace-1".parse().unwrap());
                response
                    .headers_mut()
                    .insert(header::SET_COOKIE, PRIVATE.parse().unwrap());
                response
            }
        }
    })
    .await;
    let resolved = format!("{HOST}=127.0.0.1,127.0.0.1=127.0.0.1");
    let mut daemon = spawn(&env, &pem, &[&resolved], T0);
    let client = daemon.client(&env).await;
    client
        .request(x100_proto::SetDaemonSetting {
            setting: x100_core::settings::DaemonSetting::TurnsWithoutProgress(250),
        })
        .await
        .unwrap();
    let project = prepared_project(&client, None).await;
    let production = EnvironmentId::from_u128(FIXED);
    let development = EnvironmentId::from_u128(FIXED + 1);
    let mut dev_config = config(format!("http://127.0.0.1:{}", dev.port));
    let reference = client
        .request(AddCredential {
            name: "isolated-test-auth".into(),
            value: Secret::new(VALUE),
            scope: CredentialScope {
                hosts: BTreeSet::from([format!("127.0.0.1:{}", dev.port)]),
                commands: BTreeSet::new(),
                projects: Projects::Only(BTreeSet::from([project])),
            },
            vault: x100_core::credential::VaultScope::Project(project),
        })
        .await
        .unwrap()
        .credential;
    dev_config.credential = Some(reference);
    dev_config.auth_header_template = Some(AuthHeaderTemplate {
        name: "authorization".into(),
        template: "Bearer {credential}".into(),
    });
    set(&client, project, development, dev_config).await;
    let mut production_config = config(format!("https://{HOST}:{}", prod.port));
    production_config.allowed_addresses.clear();
    set(&client, project, production, production_config.clone()).await;

    say(&client, project, "DISCOVER HTTP").await;
    until(&client, project, "the discovery tool", |p| {
        p.actions()
            .any(|a| {
                matches!(
                    &a.action.request,
                    Request::Tool {
                        call: x100_core::tool::ToolCall::Environments {},
                        ..
                    }
                ) && a.state == ActionState::CarriedOut
            })
            .then_some(())
    })
    .await;
    say(&client, project, "TEST DEVELOPMENT REQUESTS").await;
    let dev_evidence = until(&client, project, "all development results", |p| {
        let items: Vec<_> = p
            .actions()
            .filter_map(|a| p.http_evidence(a.action.id))
            .filter(|e| e.environment == development)
            .cloned()
            .collect();
        (items.len() == 5).then_some(items)
    })
    .await;
    assert_eq!(
        dev_evidence
            .iter()
            .filter(|e| e.status == HttpStatus::Refused)
            .count(),
        3
    );
    let authenticated = dev_evidence
        .iter()
        .find(|e| {
            e.credential_use == HttpCredentialUse::Injected
                && e.output.as_ref().is_some_and(|out| out.status == 200)
        })
        .unwrap();
    let output = authenticated.output.as_ref().unwrap();
    assert_eq!(output.headers["x-request-id"], ["[masked]"]);
    assert!(output.display_truncated);
    assert_eq!(output.digest_covers, DigestCoverage::Whole);
    assert!(output.body.ends_with("[mas"));
    let requests = dev_seen.lock().unwrap().clone();
    assert_eq!(requests.len(), 2);
    assert_eq!(
        requests[0],
        (
            "/api/name?label=two+words%26more".into(),
            true,
            json!({"name":"Fernleaf"})
        )
    );
    assert_eq!(*redirected.lock().unwrap(), 0);

    let blocked = operation(&client, project, production, 10, "Fernleaf", "/api/name").await;
    assert!(
        evidence(&client, project, blocked)
            .await
            .detail
            .unwrap()
            .contains("no resolved address")
    );
    assert!(prod_seen.lock().unwrap().is_empty());
    production_config
        .allowed_addresses
        .insert("127.0.0.1".parse().unwrap());
    set(&client, project, production, production_config.clone()).await;

    let first = operation(&client, project, production, 11, "Fernleaf", "/api/name").await;
    state(&client, project, first, ActionState::Held).await;
    let snapshot = common::caught_up(&client, project).await;
    let Request::EnvironmentHttp(binding) = &snapshot.action(first).unwrap().action.request else {
        panic!("HTTP binding")
    };
    let shown = serde_json::to_string(binding.request.as_ref().unwrap()).unwrap();
    assert!(shown.contains("Fernleaf") && shown.contains("[masked]"));
    assert!(!shown.contains("body-password-test") && !shown.contains("query-password-test"));
    assert!(!shown.contains("confirm") && !shown.contains("force"));
    let approval = binding.approval_view().unwrap();
    let names = x100_client::wording::Names {
        project: &snapshot,
        daemon: &Default::default(),
        files: &Default::default(),
    };
    let details = x100_client::wording::request_details(
        &names,
        &snapshot.action(first).unwrap().action.request,
    )
    .join("\n");
    assert_eq!(
        serde_json::from_str::<Value>(&details).unwrap(),
        serde_json::to_value(approval).unwrap()
    );
    assert_eq!(
        approval.method,
        x100_core::environment::http::HttpMethod::Post
    );
    assert_eq!(approval.path, "/api/name");
    assert_eq!(approval.query["force"], "true");
    assert_eq!(approval.query["password"], "[masked]");
    assert_eq!(approval.headers["accept-language"], "en");
    assert_eq!(
        approval.body.as_ref().unwrap()["options"],
        json!({"confirm": true, "token":"[masked]"})
    );
    assert!(prod_seen.lock().unwrap().is_empty());
    let (a, b) = tokio::join!(
        approve(&client, project, first),
        approve(&client, project, first)
    );
    assert!(a.is_ok() ^ b.is_ok());
    let answered = evidence(&client, project, first).await;
    assert_eq!(answered.approval, Some(Decision::Approved));
    let output = answered.output.unwrap();
    assert_eq!(output.body, r#"{"public":"updated"}"#);
    assert_eq!(output.headers.len(), 1);
    assert_eq!(
        prod_seen.lock().unwrap()[0].2,
        json!({"name":"Fernleaf", "password":"body-password-test", "options":{"confirm":true,"token":"nested-token-test"}})
    );

    operation(&client, project, production, 11, "Different", "/api/name").await;
    replied(&client, project, first, "answered").await;
    let changed = operation(
        &client,
        project,
        production,
        12,
        "Different",
        "/api/delete_account",
    )
    .await;
    state(&client, project, changed, ActionState::Held).await;
    let changed_snapshot = common::caught_up(&client, project).await;
    let Request::EnvironmentHttp(changed_request) =
        &changed_snapshot.action(changed).unwrap().action.request
    else {
        panic!("HTTP binding")
    };
    assert_eq!(
        changed_request.approval_view().unwrap().path,
        "/api/delete_account"
    );
    assert_eq!(
        changed_request
            .approval_view()
            .unwrap()
            .body
            .as_ref()
            .unwrap()["name"],
        "Different"
    );
    assert_ne!(approval.path, changed_request.approval_view().unwrap().path);
    assert_eq!(prod_seen.lock().unwrap().len(), 1);
    set(&client, project, production, production_config).await;
    assert!(
        evidence(&client, project, changed)
            .await
            .detail
            .unwrap()
            .contains("capability changed")
    );
    assert!(approve(&client, project, changed).await.is_err());

    let expired = operation(&client, project, production, 13, "Expired", "/api/name").await;
    state(&client, project, expired, ActionState::Held).await;
    client
        .request(SetClock {
            at: Timestamp::from_millis(T0 + 121_000),
        })
        .await
        .unwrap();
    operation(&client, project, production, 13, "Expired", "/api/name").await;
    replied(&client, project, expired, "refused").await;
    assert!(
        evidence(&client, project, expired)
            .await
            .detail
            .unwrap()
            .contains("expired")
    );
    assert!(approve(&client, project, expired).await.is_err());

    let crash = operation(&client, project, production, 14, "Last", "/api/crash").await;
    state(&client, project, crash, ActionState::Held).await;
    approve(&client, project, crash).await.unwrap();
    tokio::time::timeout(WAIT, async {
        while prod_seen.lock().unwrap().len() < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    daemon.kill9();
    drop(client);

    let mut daemon = spawn(&env, &pem, &[&resolved], T0 + 121_000);
    let client = daemon.client(&env).await;
    let unknown = evidence(&client, project, crash).await;
    assert_eq!(unknown.status, HttpStatus::Unknown);
    let (_, again) = operation_said(&client, project, production, 14, "Last", "/api/crash").await;
    handled(&client, project, again).await;
    replied(&client, project, crash, "unknown").await;
    let retry = operation(&client, project, production, 15, "Retry", "/api/name").await;
    assert!(
        evidence(&client, project, retry)
            .await
            .detail
            .unwrap()
            .contains("reconciliation")
    );
    assert_eq!(prod_seen.lock().unwrap().len(), 2);
    client
        .request(ReconcileEnvironmentHttp {
            project,
            operation: crash,
        })
        .await
        .unwrap();
    let later = operation(
        &client,
        project,
        production,
        16,
        "After review",
        "/api/name",
    )
    .await;
    state(&client, project, later, ActionState::Held).await;

    let folded = common::caught_up(&client, project).await;
    let log = client
        .request(x100_proto::ReadLog {
            log: x100_proto::LogId::Project(project),
            page: x100_proto::Page::OldestFirst {
                after: None,
                limit: 1000,
            },
        })
        .await
        .unwrap();
    let log = serde_json::to_string(&log).unwrap();
    for masked in [
        VALUE,
        PRIVATE,
        "body-password-test",
        "query-password-test",
        "nested-token-test",
    ] {
        assert!(!log.contains(masked));
    }
    assert!(folded.http_reconciled(crash));
    let lease = binding.lease;
    let thread = client
        .request(x100_proto::ReadThread {
            project,
            thread: x100_core::thread::ThreadKey::run(folded.project().unwrap().lead, lease.run)
                .into(),
            after: Default::default(),
            limit: 500,
        })
        .await
        .unwrap();
    assert!(thread.slice.rows.iter().any(|row| {
        matches!(
            &row.body,
            Item::Action { steps, .. }
                if steps.iter().any(|s| matches!(&s.step, Step::EnvironmentHttp(ev) if ev.operation_id == first))
        )
    }));
    let lead = folded.project().unwrap().lead;
    let entries = x100_client::thread_view::read_agent_items(&client, project, lead)
        .await
        .unwrap();
    let discovery = entries
        .iter()
        .find_map(|e| match &e.body {
            Item::ToolResult { output, .. } if output.contains("\"capabilities\"") => Some(output),
            _ => None,
        })
        .expect("agent discovery reply");
    assert!(discovery.contains("\"http\""));
    assert!(
        !discovery.contains(&reference.to_string()) && !discovery.contains("isolated-test-auth")
    );
    let replies: Vec<Value> = entries
        .iter()
        .filter_map(|entry| {
            let Item::ToolResult { output, .. } = &entry.body else {
                return None;
            };
            serde_json::from_str(output).ok()
        })
        .collect();
    let duplicates: Vec<_> = replies
        .iter()
        .filter(|reply| reply["operation_id"] == first.to_string() && reply["status"] == "answered")
        .collect();
    assert_eq!(
        duplicates.len(),
        1,
        "the later call returned the approved outcome"
    );
    assert_eq!(duplicates[0]["output"]["body"], r#"{"public":"updated"}"#);
    assert!(replies.iter().any(|reply|
        reply["operation_id"] == crash.to_string() && reply["status"] == "unknown"
    ));
    let transcript = serde_json::to_string(&entries).unwrap();
    assert!(
        !transcript.contains(VALUE)
            && !transcript.contains(PRIVATE)
            && !transcript.contains("body-password-test")
    );
    daemon.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn identical_operation_ids_in_two_projects_keep_their_own_pending_requests() {
    let env = Env::new();
    std::fs::write(env.scripts.join("fake.toml"), SCRIPT).unwrap();
    let pem = env.dir.path().join("test-ca.pem");
    let tls = standin::tls(&pem, vec![HOST.into()]);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let upstream = Server::start(Some(tls), {
        let seen = Arc::clone(&seen);
        move |req| {
            let seen = Arc::clone(&seen);
            async move {
                let (_, body) = body_of(req).await;
                let body: Value = serde_json::from_slice(&body).unwrap();
                seen.lock()
                    .unwrap()
                    .push(body["name"].as_str().unwrap().to_owned());
                respond(200, r#"{"public":"updated"}"#)
            }
        }
    })
    .await;
    let resolved = format!("{HOST}=127.0.0.1");
    let mut daemon = spawn(&env, &pem, &[&resolved], T0);
    let client = daemon.client(&env).await;
    client
        .request(x100_proto::SetDaemonSetting {
            setting: x100_core::settings::DaemonSetting::TurnsWithoutProgress(250),
        })
        .await
        .unwrap();
    let mut projects = Vec::new();
    let production = EnvironmentId::from_u128(FIXED);
    for name in ["first", "second"] {
        let folder = env.project_dir(name);
        std::fs::create_dir_all(&folder).unwrap();
        let project = prepared_project(&client, Some(folder)).await;
        set(
            &client,
            project,
            production,
            config(format!("https://{HOST}:{}", upstream.port)),
        )
        .await;
        let id = operation(&client, project, production, 42, name, "/api/name").await;
        state(&client, project, id, ActionState::Held).await;
        projects.push((project, id));
    }
    assert!(seen.lock().unwrap().is_empty());
    for (project, id) in projects {
        approve(&client, project, id).await.unwrap();
        assert_eq!(
            evidence(&client, project, id).await.status,
            HttpStatus::Answered
        );
    }
    assert_eq!(*seen.lock().unwrap(), ["first", "second"]);
    daemon.terminate();
}
