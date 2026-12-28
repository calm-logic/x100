mod common;

use std::collections::HashMap;
use std::net::{IpAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{DaemonProc, Env, WAIT, create_project, recorded};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use x100_client::{Client, ClientError};
use x100_core::action::{
    ActionKind, ActionState, AskMeAbout, ClassifiedBy, Decision, Request, Risk,
};
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::fold::{ActionRecord, ProjectState};
use x100_core::id::{ActionId, AgentId, ProjectId};
use x100_core::project::SettingChange;
use x100_core::run::Lease;
use x100_core::thread::ItemBody as Item;
use x100_proto::{ChangeProjectSetting, DecideAction, ErrorCode, LogId, LogPage, Page, ReadLog};

const DEPLOY_HOST: &str = "api.vercel.com";
const REGISTRY_HOST: &str = "registry.npmjs.org";
const UNKNOWN_HOST: &str = "mail.x100.test";
const GIT_HOST: &str = "github.com";
const NAS_HOST: &str = "nas.x100.test";

const SCRIPT: &str = r##"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "DEPLOY" }
repeat = true
steps = [
  { run = "echo {{input:Port}} > port.txt; curl -s -o /dev/null -w '%{http_code}\n' -X POST http://api.vercel.com:{{input:Port}}/v13/deployments >> deploy.txt" },
  { text = "deploy tried" },
]

[[turn]]
when = { input_contains = "FETCH" }
repeat = true
steps = [
  { run = "curl -s -o /dev/null -w '%{http_code}\n' http://registry.npmjs.org:{{input:Port}}/left-pad >> fetch.txt; curl -s -o /dev/null -w '%{http_code}\n' --noproxy '' http://127.0.0.1:9/ >> loopback.txt" },
]

# An audit call writes to the registry, so it is rated Medium; the second read finds nobody there.
[[turn]]
when = { input_contains = "AUDIT" }
repeat = true
steps = [
  { run = "curl -s -o /dev/null -w '%{http_code}\n' -X POST http://registry.npmjs.org:{{input:Port}}/-/npm/v1/security/audits >> audit.txt; curl -s -o /dev/null -w '%{http_code}\n' http://registry.npmjs.org:{{input:Closed}}/gone >> gone.txt" },
]

[[turn]]
when = { input_contains = "MAIL" }
repeat = true
steps = [
  { run = "curl -s -o /dev/null -w '%{http_code}\n' -X POST http://mail.x100.test:{{input:Port}}/send >> mail.txt" },
]

# Git's smart HTTP: a fetch's discovery and pack, then a push's, the discovery with a token in its
# query, and a code host's API write.
[[turn]]
when = { input_contains = "GIT" }
repeat = true
steps = [
  { run = "g=http://github.com:{{input:Port}}/o/r.git; c='curl -s -o /dev/null -w %{http_code}\\n'; $c \"$g/info/refs?service=git-upload-pack\" >> git.txt; $c -X POST $g/git-upload-pack >> git.txt; $c \"$g/info/refs?service=git-receive-pack&access_token=s3cret-in-query\" >> git.txt; $c -X POST $g/git-receive-pack >> git.txt; $c -X POST http://github.com:{{input:Port}}/repos/o/r/issues >> git.txt; $c -X POST http://github.com:{{input:Port}}/api/webhooks/123/w3bhook-s3cret-token >> git.txt; $c -X POST -H 'Content-Type: application/x-git-receive-pack-request' http://github.com:{{input:Port}}/repos/o/r/issues/1 >> git.txt" },
]

[[turn]]
when = { input_contains = "HOME SERVER" }
repeat = true
steps = [
  { run = "curl -s -o /dev/null -w '%{http_code}\n' http://nas.x100.test:{{input:Port}}/status >> nas.txt" },
]

[[turn]]
when = { input_contains = "STORE" }
repeat = true
steps = [
  { run = "curl -s -o /dev/null -w '%{http_code}\n' -X POST http://nas.x100.test:{{input:Port}}/files >> store.txt" },
]

[[turn]]
when = { input_contains = "ASK A QUESTION" }
repeat = true
steps = [{ call = { ask = { text = "Gated.", header = "Next", options = [ { label = "Yes", description = "Go on", recommended = true }, { label = "No", description = "Hold off" } ] } } }]

# An approved request is tried again, twice: the first goes through once, the second is held.
[[turn]]
when = { input_contains = "Send exactly the same request once more" }
repeat = true
steps = [
  { text = "approved: {{input}}" },
  { run = "for i in 1 2; do curl -s -o /dev/null -w '%{http_code}\n' -X POST http://api.vercel.com:$(cat port.txt)/v13/deployments >> deploy.txt; done" },
]

[[turn]]
when = { input_contains = "held action was Denied" }
repeat = true
steps = [{ text = "told: {{input}}" }]

[[turn]]
when = { input_contains = "You were cut off before you finished" }
steps = [{ text = "taken over" }]

[[turn]]
when = { input_contains = "CRASH" }
steps = [{ crash = 3 }]

[[turn]]
repeat = true
steps = [{ text = "noted: {{input}}" }]
"##;

type Seen = Arc<Mutex<HashMap<String, usize>>>;

async fn server() -> (u16, Seen) {
    server_at([127, 0, 0, 1].into()).await
}

async fn server_at(ip: IpAddr) -> (u16, Seen) {
    let listener = TcpListener::bind((ip, 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen: Seen = Arc::default();
    let log = Arc::clone(&seen);
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let log = Arc::clone(&log);
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut buf = [0u8; 4096];
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => head.extend_from_slice(&buf[..n]),
                    }
                }
                let head = String::from_utf8_lossy(&head).into_owned();
                let host = head
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.eq_ignore_ascii_case("host").then(|| v.trim().to_owned())
                    })
                    .unwrap_or_default();
                let host = host.split(':').next().unwrap_or_default().to_owned();
                *log.lock().unwrap().entry(host).or_default() += 1;
                let reply = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";
                let _ = s.write_all(reply.as_bytes()).await;
            });
        }
    });
    (port, seen)
}

fn sent(seen: &Seen, host: &str) -> usize {
    seen.lock().unwrap().get(host).copied().unwrap_or(0)
}

fn spawn(env: &Env) -> DaemonProc {
    spawn_with(env, [127, 0, 0, 1].into())
}

fn spawn_with(env: &Env, nas: IpAddr) -> DaemonProc {
    std::fs::write(env.scripts.join("fake.toml"), SCRIPT).unwrap();
    let mut args = env.daemon_args(Path::new(env!("CARGO_BIN_EXE_x100d-fake-harness")));
    args.extend(["--fake-clock".into(), "1794000000000".into()]);
    let resolve = format!(
        "{DEPLOY_HOST}=127.0.0.1,{REGISTRY_HOST}=127.0.0.1,{UNKNOWN_HOST}=127.0.0.1,{GIT_HOST}=127.0.0.1,{NAS_HOST}={nas}"
    );
    DaemonProc::spawn_adding(args, &[(x100d::PROXY_RESOLVE_ENV, resolve)])
}

struct Project {
    id: ProjectId,
    lead: AgentId,
    work: PathBuf,
}

async fn project(client: &Client, env: &Env, name: &str, level: AskMeAbout) -> Project {
    let id = create_project(client, env, name).await;
    client
        .request(ChangeProjectSetting {
            project: id,
            change: SettingChange::AskMeAbout(level),
        })
        .await
        .expect("the level is set");
    client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&id)?.project()?;
            (p.settings.ask_me_about == level).then_some(())
        })
        .await
        .unwrap();
    let lead = client.project(id).unwrap().project().unwrap().lead;
    let work = x100_store::Git::new(PathBuf::from(env.project_dir(name))).worktree_path(lead);
    Project { id, lead, work }
}

async fn say(client: &Client, p: &Project, body: &str) {
    client.send_chat(p.id, body, vec![], None).await.unwrap();
}

async fn settled(client: &Client, p: &Project) {
    client
        .wait_for(WAIT, |s| {
            let st = s.projects.get(&p.id)?;
            let a = st.agent(p.lead)?;
            let running = a.leases.iter().any(|d| {
                st.lease(*d)
                    .is_some_and(|r| r.state == x100_core::run::LeaseState::Running)
            });
            (a.inbox.is_empty() && !running).then_some(())
        })
        .await
        .expect("the project lead's turn ended");
}

async fn lines(dir: &Path, file: &str, n: usize) -> Vec<String> {
    let until = Instant::now() + WAIT;
    loop {
        let text = std::fs::read_to_string(dir.join(file)).unwrap_or_default();
        let got: Vec<String> = text.lines().map(str::to_owned).collect();
        if got.len() >= n {
            return got;
        }
        assert!(
            Instant::now() < until,
            "{file} has {got:?}, wanted {n} lines"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn egress_to<'a>(s: &'a ProjectState, host: &'a str) -> impl Iterator<Item = &'a ActionRecord> {
    s.actions()
        .filter(move |a| matches!(&a.action.request, Request::Egress { host: h, .. } if h == host))
}

fn asks(a: &ActionRecord) -> bool {
    matches!(&a.action.request, Request::Tool { call, .. } if matches!(call, x100_core::tool::ToolCall::Ask { .. }))
}

fn asked_it(s: &ProjectState) -> bool {
    s.messages().any(|m| m.message.body == "Gated.")
}

async fn state(client: &Client, p: &Project) -> ProjectState {
    common::caught_up(client, p.id).await
}

async fn action(
    client: &Client,
    p: &Project,
    f: impl Fn(&ProjectState) -> Option<ActionRecord>,
) -> ActionRecord {
    client
        .wait_for(WAIT, |s| {
            f(s.projects.get(&p.id)?)
                .filter(|a| !matches!(a.state, ActionState::Proposed | ActionState::Classified))
        })
        .await
        .expect("the action is in the log, ruled on")
}

async fn decide(client: &Client, p: &Project, action: ActionId, decision: Decision) {
    client
        .request(DecideAction {
            project: p.id,
            action,
            decision,
        })
        .await
        .expect("the decision is taken");
}

async fn said(client: &Client, p: &Project, needle: &str) -> (Lease, String) {
    let until = Instant::now() + WAIT;
    loop {
        let entries = x100_client::thread_view::read_agent_items(client, p.id, p.lead)
            .await
            .unwrap();
        let hit = entries.iter().find_map(|e| match &e.body {
            Item::Text { text } if text.contains(needle) => Some((e.lease?, text.clone())),
            _ => None,
        });
        if let Some(hit) = hit {
            return hit;
        }
        if Instant::now() >= until {
            let words = entries.iter().filter_map(|e| match &e.body {
                Item::Text { text } => Some(text.as_str()),
                _ => None,
            });
            let words: Vec<_> = words.collect();
            let s = state(client, p).await;
            let connections: Vec<_> = s.leases().map(|l| (l.lease, &l.state)).collect();
            panic!("nothing said {needle:?}, only {words:#?}; connections: {connections:#?}");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn at_high_risk_only_a_deploy_waits_for_the_builder_and_the_rest_goes_through() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let env = Env::new();
    let (port, seen) = server().await;
    let mut daemon = spawn(&env);
    let client = env.client().await;
    let p = project(&client, &env, "gated", AskMeAbout::HighRiskOnly).await;

    say(&client, &p, &format!("FETCH\nPort: {port}")).await;
    assert_eq!(lines(&p.work, "fetch.txt", 1).await, ["200"]);
    assert_eq!(lines(&p.work, "loopback.txt", 1).await, ["403"]);
    assert_eq!(sent(&seen, REGISTRY_HOST), 1);
    let fetched = action(&client, &p, |s| {
        egress_to(s, REGISTRY_HOST)
            .find(|a| a.state == ActionState::CarriedOut)
            .cloned()
    })
    .await;
    let c = fetched.classification.unwrap();
    assert_eq!((c.risk, c.by), (Risk::Low, ClassifiedBy::Rules));
    let loopback = action(&client, &p, |s| {
        egress_to(s, "127.0.0.1")
            .find(|a| a.state == ActionState::Failed)
            .cloned()
    })
    .await;
    assert!(
        loopback
            .classification
            .unwrap()
            .why
            .contains("egress.refused_by_proxy")
    );
    let events = log(&client, p.id).await;
    assert_eq!(
        recorded(&events, fetched.action.id),
        ["routine, carried out"]
    );
    assert_eq!(recorded(&events, loopback.action.id), ["routine, not sent"]);

    let closed = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    say(
        &client,
        &p,
        &format!("AUDIT\nPort: {port}\nClosed: {closed}"),
    )
    .await;
    assert_eq!(lines(&p.work, "audit.txt", 1).await, ["200"]);
    lines(&p.work, "gone.txt", 1).await;
    assert_eq!(
        sent(&seen, REGISTRY_HOST),
        2,
        "the read before, and the audit"
    );
    let audit = action(&client, &p, |s| {
        egress_to(s, REGISTRY_HOST)
            .find(|a| {
                matches!(&a.action.request, Request::Egress { method, .. } if method == "POST")
                    && a.state == ActionState::CarriedOut
            })
            .cloned()
    })
    .await;
    assert_eq!(audit.classification.unwrap().risk, Risk::Medium);
    let gone = action(&client, &p, |s| {
        egress_to(s, REGISTRY_HOST)
            .find(|a| a.state == ActionState::Failed)
            .cloned()
    })
    .await;
    assert!(gone.error.is_some_and(|e| !e.is_empty()));
    let events = log(&client, p.id).await;
    assert_eq!(
        recorded(&events, audit.action.id),
        ["proposed", "classified", "allowed", "carried out"]
    );
    assert_eq!(recorded(&events, gone.action.id), ["routine, failed"]);

    say(&client, &p, "ASK A QUESTION").await;
    let asking = action(&client, &p, |s| {
        s.actions()
            .find(|a| asks(a) && a.state == ActionState::CarriedOut)
            .cloned()
    })
    .await;
    assert_eq!(asking.classification.unwrap().risk, Risk::Low);
    assert!(asked_it(&state(&client, &p).await));

    say(&client, &p, &format!("DEPLOY\nPort: {port}")).await;
    assert_eq!(lines(&p.work, "deploy.txt", 1).await, ["403"]);
    assert_eq!(sent(&seen, DEPLOY_HOST), 0);
    let held = action(&client, &p, |s| egress_to(s, DEPLOY_HOST).next().cloned()).await;
    assert_eq!(held.state, ActionState::Held);
    let c = held.classification.clone().unwrap();
    assert_eq!(
        (c.kind, c.risk),
        (ActionKind::DeployToProduction, Risk::High)
    );
    let Request::Egress {
        lease: proposer, ..
    } = held.action.request
    else {
        unreachable!()
    };

    settled(&client, &p).await;
    say(&client, &p, "CRASH").await;
    client
        .wait_for(WAIT, |s| {
            let st = s.projects.get(&p.id)?;
            (!st.lease(proposer)?.state.is_live()).then_some(())
        })
        .await
        .unwrap();

    decide(&client, &p, held.action.id, Decision::Approved).await;
    let (lease, text) = said(&client, &p, "approved: ").await;
    assert_eq!(
        lease,
        x100_core::run::Lease {
            run: proposer.run,
            generation: proposer.generation + 1
        },
        "the decision reached the run's next lease generation"
    );
    assert!(text.contains(&held.action.id.to_string()), "{text}");
    assert_eq!(lines(&p.work, "deploy.txt", 3).await, ["403", "200", "403"]);
    assert_eq!(sent(&seen, DEPLOY_HOST), 1, "allowed once, not twice");
    let s = state(&client, &p).await;
    assert_eq!(
        s.action(held.action.id).unwrap().state,
        ActionState::CarriedOut
    );
    let again: Vec<_> = egress_to(&s, DEPLOY_HOST)
        .filter(|a| a.action.id != held.action.id)
        .collect();
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].state, ActionState::Held);

    let denied = again[0].action.id;
    decide(&client, &p, denied, Decision::Denied).await;
    let (_, told) = said(&client, &p, "told: ").await;
    assert!(told.contains(&denied.to_string()), "{told}");
    assert_eq!(sent(&seen, DEPLOY_HOST), 1);
    assert_eq!(
        state(&client, &p).await.action(denied).unwrap().state,
        ActionState::Denied
    );
    let events = log(&client, p.id).await;
    assert_eq!(
        recorded(&events, held.action.id),
        ["proposed", "classified", "held", "approved", "carried out"]
    );
    assert_eq!(
        recorded(&events, denied),
        ["proposed", "classified", "held", "denied"]
    );
    let twice = client
        .request(DecideAction {
            project: p.id,
            action: denied,
            decision: Decision::Approved,
        })
        .await;
    assert!(
        matches!(twice, Err(ClientError::Rpc(ref e)) if e.code == ErrorCode::WrongState),
        "{twice:?}"
    );
    let missing = client
        .request(DecideAction {
            project: p.id,
            action: ActionId::from_u128(7),
            decision: Decision::Approved,
        })
        .await;
    assert!(
        matches!(missing, Err(ClientError::Rpc(ref e)) if e.code == ErrorCode::NotFound),
        "{missing:?}"
    );

    say(&client, &p, &format!("MAIL\nPort: {port}")).await;
    assert_eq!(lines(&p.work, "mail.txt", 1).await, ["403"]);
    assert_eq!(sent(&seen, UNKNOWN_HOST), 0);
    let mail = action(&client, &p, |s| egress_to(s, UNKNOWN_HOST).next().cloned()).await;
    assert_eq!(mail.state, ActionState::Held);
    let c = mail.classification.unwrap();
    assert_eq!(
        (c.kind, c.risk, c.by),
        (ActionKind::Other, Risk::High, ClassifiedBy::Rules)
    );
    assert!(
        c.why.contains("classifier.not_connected.write"),
        "{}",
        c.why
    );
    let events = log(&client, p.id).await;
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, ProjectEvent::OneOffCalled(_))),
        "nothing was asked"
    );
    assert_eq!(
        recorded(&events, mail.action.id),
        ["proposed", "classified", "held"]
    );

    daemon.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_level_decides_what_waits() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let env = Env::new();
    let (port, seen) = server().await;
    let mut daemon = spawn(&env);
    let client = env.client().await;

    let free = project(&client, &env, "free", AskMeAbout::Nothing).await;
    say(&client, &free, "ASK A QUESTION").await;
    action(&client, &free, |s| {
        s.actions()
            .find(|a| asks(a) && a.state == ActionState::CarriedOut)
            .cloned()
    })
    .await;
    say(&client, &free, &format!("DEPLOY\nPort: {port}")).await;
    assert_eq!(lines(&free.work, "deploy.txt", 1).await, ["200"]);
    assert_eq!(sent(&seen, DEPLOY_HOST), 1);
    let s = state(&client, &free).await;
    assert!(s.held_actions().next().is_none(), "nothing is held");
    assert!(asked_it(&s));

    let asked = project(&client, &env, "asked", AskMeAbout::EveryDecision).await;
    say(&client, &asked, "ASK A QUESTION").await;
    action(&client, &asked, |s| {
        s.actions()
            .find(|a| asks(a) && a.state == ActionState::Held)
            .cloned()
    })
    .await;
    say(&client, &asked, &format!("DEPLOY\nPort: {port}")).await;
    assert_eq!(lines(&asked.work, "deploy.txt", 1).await, ["403"]);
    assert_eq!(sent(&seen, DEPLOY_HOST), 1);
    let s = state(&client, &asked).await;
    let asking = s.actions().find(|a| asks(a)).cloned().unwrap();
    assert_eq!(asking.state, ActionState::Held);
    assert!(!asked_it(&s), "a held call has done nothing");
    assert_eq!(
        egress_to(&s, DEPLOY_HOST).next().unwrap().state,
        ActionState::Held
    );

    decide(&client, &asked, asking.action.id, Decision::Approved).await;
    let s = state(&client, &asked).await;
    assert_eq!(
        s.action(asking.action.id).unwrap().state,
        ActionState::CarriedOut
    );
    assert!(asked_it(&s));
    let (_, noted) = said(&client, &asked, "noted: Your held action was Approved").await;
    assert!(noted.contains(&asking.action.id.to_string()), "{noted}");

    daemon.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_git_fetch_goes_through_a_push_is_held_and_each_line_names_its_path() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let env = Env::new();
    let (port, seen) = server().await;
    let mut daemon = spawn(&env);
    let client = env.client().await;
    let p = project(&client, &env, "git", AskMeAbout::HighRiskOnly).await;
    say(&client, &p, &format!("GIT\nPort: {port}")).await;
    assert_eq!(
        lines(&p.work, "git.txt", 7).await,
        ["200", "200", "403", "403", "200", "200", "403"],
        "the fetch and the API writes went, the pushes were held"
    );
    assert_eq!(sent(&seen, GIT_HOST), 4);
    let s = state(&client, &p).await;
    let by_path = |path: &str, method: &str| {
        egress_to(&s, GIT_HOST)
            .find(|a| {
                matches!(&a.action.request, Request::Egress { path: p, method: m, .. }
                    if p == path && m == method)
            })
            .cloned()
            .unwrap_or_else(|| {
                panic!(
                    "no {method} {path} among {:#?}",
                    s.actions().collect::<Vec<_>>()
                )
            })
    };
    let rated = |a: &ActionRecord| a.classification.clone().expect("rated");
    let fetch = by_path("/o/r.git/git-upload-pack", "POST");
    assert_eq!(fetch.state, ActionState::CarriedOut);
    let why = rated(&fetch).why;
    assert!(
        why.contains("egress.git.fetch: POST /o/r.git/git-upload-pack to github.com"),
        "{why}"
    );
    assert_eq!(rated(&fetch).risk, Risk::Low);
    let discoveries: Vec<ActionState> = egress_to(&s, GIT_HOST)
        .filter(|a| {
            matches!(&a.action.request, Request::Egress { path, method, .. }
                if path == "/o/r.git/info/refs" && method == "GET")
        })
        .map(|a| a.state)
        .collect();
    assert!(
        discoveries.contains(&ActionState::CarriedOut) && discoveries.contains(&ActionState::Held),
        "the fetch's discovery went and the push's was held: {discoveries:?}"
    );
    for push in [
        s.actions()
            .find(|a| {
                matches!(&a.action.request, Request::Egress { path, method, .. }
            if path == "/o/r.git/info/refs" && method == "GET"
                && a.state == ActionState::Held)
            })
            .cloned()
            .expect("the push's discovery"),
        by_path("/o/r.git/git-receive-pack", "POST"),
    ] {
        assert_eq!(push.state, ActionState::Held, "{push:?}");
        let r = rated(&push);
        assert_eq!((r.risk, r.kind), (Risk::High, ActionKind::SendOutside));
        assert!(r.why.contains("[egress.git.push: "), "{}", r.why);
    }
    let api = by_path("/repos/o/r/issues", "POST");
    let r = rated(&api);
    assert_eq!(api.state, ActionState::CarriedOut);
    assert_eq!(r.risk, Risk::Medium);
    assert!(
        r.why
            .contains("egress.forge.write: POST /repos/o/r/issues to github.com"),
        "{}",
        r.why
    );
    let events = format!("{:?}", log(&client, p.id).await);
    assert!(
        !events.contains("s3cret-in-query"),
        "the token is in the log"
    );
    assert!(!events.contains("service="), "a query is in the log");
    assert!(
        !events.contains("w3bhook-s3cret-token"),
        "the webhook's secret is in the log"
    );
    let hook = by_path("/api/webhooks/123/<cut>", "POST");
    assert_eq!(hook.state, ActionState::CarriedOut);
    let typed = by_path("/repos/o/r/issues/1", "POST");
    assert_eq!(typed.state, ActionState::Held);
    assert!(
        rated(&typed).why.contains("[egress.git.push: "),
        "{}",
        rated(&typed).why
    );
    assert!(
        !events.contains("x-git-receive-pack-request"),
        "a header value is in the log"
    );
    daemon.terminate();
}

fn own_private_address() -> Option<IpAddr> {
    let probe = UdpSocket::bind("0.0.0.0:0").unwrap();
    let own = probe
        .connect("192.0.2.1:9")
        .and_then(|()| probe.local_addr())
        .map(|at| at.ip());
    match own {
        Ok(IpAddr::V4(ip)) if ip.is_private() => Some(ip.into()),
        other => {
            let why = format!("it has no private address of its own: {other:?}");
            common::available::missing("network", &why);
            None
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn approving_a_request_to_a_name_does_not_approve_the_private_address_it_leads_to() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let Some(own) = own_private_address() else {
        return;
    };
    let env = Env::new();
    let (port, seen) = server_at(own).await;
    let mut daemon = spawn_with(&env, own);
    let client = env.client().await;
    let p = project(&client, &env, "store", AskMeAbout::MediumAndUp).await;
    for (n, private) in [(1, vec![]), (2, vec![own])] {
        say(&client, &p, &format!("STORE\nPort: {port}")).await;
        assert_eq!(lines(&p.work, "store.txt", n).await[n - 1], "403");
        assert_eq!(sent(&seen, NAS_HOST), 0, "nothing reached it");
        let held = action(&client, &p, |s| {
            egress_to(s, NAS_HOST)
                .find(|a| a.state == ActionState::Held)
                .cloned()
        })
        .await;
        assert!(
            matches!(&held.action.request, Request::Egress { private: p, .. } if *p == private),
            "{n}: {held:?}"
        );
        settled(&client, &p).await;
        if n == 2 {
            say(&client, &p, &format!("STORE\nPort: {port}")).await;
            assert_eq!(lines(&p.work, "store.txt", 3).await[2], "403");
            settled(&client, &p).await;
            let s = state(&client, &p).await;
            let asked = egress_to(&s, NAS_HOST).count();
            assert_eq!(asked, 2, "the retry waits with the address it leads to");
            let events = log(&client, p.id).await;
            let by_name = egress_to(&s, NAS_HOST)
                .find(|a| a.state == ActionState::Failed)
                .expect("the approved request to the name ended");
            assert_eq!(
                recorded(&events, by_name.action.id),
                ["proposed", "classified", "held", "approved", "not sent"]
            );
        }
        decide(&client, &p, held.action.id, Decision::Approved).await;
        settled(&client, &p).await;
    }
    say(&client, &p, &format!("STORE\nPort: {port}")).await;
    assert_eq!(lines(&p.work, "store.txt", 4).await[3], "200");
    assert_eq!(sent(&seen, NAS_HOST), 1);
    daemon.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_private_address_waits_once_and_is_remembered_for_the_project() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let Some(own) = own_private_address() else {
        return;
    };
    let env = Env::new();
    let (port, seen) = server_at(own).await;
    let mut daemon = spawn_with(&env, own);
    let client = env.client().await;
    let p = project(&client, &env, "nas", AskMeAbout::HighRiskOnly).await;
    let ask = format!("HOME SERVER\nPort: {port}");
    say(&client, &p, &ask).await;
    assert_eq!(lines(&p.work, "nas.txt", 1).await, ["403"]);
    assert_eq!(sent(&seen, NAS_HOST), 0, "nothing reached it");
    let held = action(&client, &p, |s| {
        egress_to(s, NAS_HOST)
            .find(|a| a.state == ActionState::Held)
            .cloned()
    })
    .await;
    assert!(
        matches!(&held.action.request, Request::Egress { private, .. } if *private == [own]),
        "{held:?}"
    );
    let rated = held.classification.clone().expect("rated");
    assert_eq!(rated.risk, Risk::High);
    assert!(
        rated.why.contains("[egress.private_address: ") && rated.why.contains(&own.to_string()),
        "{}",
        rated.why
    );
    settled(&client, &p).await;

    decide(&client, &p, held.action.id, Decision::Approved).await;
    settled(&client, &p).await;
    for n in 2..4 {
        say(&client, &p, &ask).await;
        assert_eq!(lines(&p.work, "nas.txt", n).await[n - 1], "200");
        settled(&client, &p).await;
    }
    assert_eq!(sent(&seen, NAS_HOST), 2);
    let s = state(&client, &p).await;
    let waits = egress_to(&s, NAS_HOST).filter(|a| a.state == ActionState::Held);
    assert_eq!(waits.count(), 0, "it asked once");
    daemon.terminate();
}

fn held_to(s: &ProjectState, host: &str) -> Vec<ActionId> {
    egress_to(s, host)
        .filter(|a| a.state == ActionState::Held)
        .map(|a| a.action.id)
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_request_tried_three_times_is_one_action_whose_approval_lets_the_next_try_through() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let env = Env::new();
    let (port, seen) = server().await;
    let mut daemon = spawn(&env);
    let client = env.client().await;
    let p = project(&client, &env, "again", AskMeAbout::HighRiskOnly).await;
    for n in 1..4 {
        say(&client, &p, &format!("DEPLOY\nPort: {port}")).await;
        assert_eq!(lines(&p.work, "deploy.txt", n).await[n - 1], "403");
        settled(&client, &p).await;
    }
    let s = state(&client, &p).await;
    assert_eq!(egress_to(&s, DEPLOY_HOST).count(), 1, "one action");
    let held = held_to(&s, DEPLOY_HOST);
    assert_eq!(held.len(), 1);
    assert_eq!(sent(&seen, DEPLOY_HOST), 0, "nothing reached it");

    decide(&client, &p, held[0], Decision::Approved).await;
    let tries = lines(&p.work, "deploy.txt", 5).await;
    assert_eq!(
        tries[3..],
        ["200", "403"],
        "the approval is for one request"
    );
    settled(&client, &p).await;
    assert_eq!(sent(&seen, DEPLOY_HOST), 1);
    let s = state(&client, &p).await;
    assert_eq!(s.action(held[0]).unwrap().state, ActionState::CarriedOut);
    let next = held_to(&s, DEPLOY_HOST);
    assert_eq!(next.len(), 1);
    assert_ne!(next, held, "the one after it waits on its own");
    daemon.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_private_address_tried_again_waits_once_and_the_log_says_nothing_was_sent() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let Some(own) = own_private_address() else {
        return;
    };
    let env = Env::new();
    let (port, seen) = server_at(own).await;
    let mut daemon = spawn_with(&env, own);
    let client = env.client().await;
    let p = project(&client, &env, "nas-again", AskMeAbout::HighRiskOnly).await;
    let ask = format!("HOME SERVER\nPort: {port}");
    for n in 1..4 {
        say(&client, &p, &ask).await;
        assert_eq!(lines(&p.work, "nas.txt", n).await[n - 1], "403");
        settled(&client, &p).await;
    }
    let s = state(&client, &p).await;
    let held = held_to(&s, NAS_HOST);
    assert_eq!(held.len(), 1, "one request waits");
    let names = x100_client::wording::Names {
        project: &s,
        daemon: &client.state().daemon,
        files: &HashMap::new(),
    };
    let told: Vec<String> = envelopes(&client, p.id)
        .await
        .iter()
        .filter(|e| matches!(&e.event, ProjectEvent::RoutineEgress(r) if r.host == NAS_HOST))
        .map(|e| x100_client::wording::line(e, &names).text)
        .collect();
    let line = format!(
        "Not sent: GET /status to {NAS_HOST}, as it leads to a private address, which is \
         asked about on its own."
    );
    assert_eq!(told, [line.clone(), line.clone(), line]);

    say(&client, &p, &format!("STORE\nPort: {port}")).await;
    assert_eq!(lines(&p.work, "store.txt", 1).await, ["403"]);
    settled(&client, &p).await;
    let s = state(&client, &p).await;
    assert_eq!(
        held_to(&s, NAS_HOST).len(),
        2,
        "another request has its own"
    );
    assert_eq!(sent(&seen, NAS_HOST), 0, "nothing reached it");

    decide(&client, &p, held[0], Decision::Approved).await;
    settled(&client, &p).await;
    say(&client, &p, &ask).await;
    assert_eq!(lines(&p.work, "nas.txt", 4).await[3], "200");
    assert_eq!(sent(&seen, NAS_HOST), 1);
    daemon.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_action_survives_a_restart_and_can_be_decided() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let env = Env::new();
    let (port, seen) = server().await;
    let mut daemon = spawn(&env);
    let client = env.client().await;
    let p = project(&client, &env, "restarted", AskMeAbout::HighRiskOnly).await;
    say(&client, &p, &format!("DEPLOY\nPort: {port}")).await;
    let held = action(&client, &p, |s| egress_to(s, DEPLOY_HOST).next().cloned()).await;
    assert_eq!(held.state, ActionState::Held);
    settled(&client, &p).await;
    drop(client);
    daemon.terminate();

    let mut daemon = spawn(&env);
    let client = env.client().await;
    let still = client
        .wait_for(WAIT, |s| {
            s.projects.get(&p.id)?.action(held.action.id).cloned()
        })
        .await
        .unwrap();
    assert_eq!(
        still.state,
        ActionState::Held,
        "still held after the restart"
    );
    decide(&client, &p, held.action.id, Decision::Approved).await;
    assert_eq!(lines(&p.work, "deploy.txt", 3).await, ["403", "200", "403"]);
    assert_eq!(sent(&seen, DEPLOY_HOST), 1);
    assert_eq!(
        state(&client, &p)
            .await
            .action(held.action.id)
            .unwrap()
            .state,
        ActionState::CarriedOut
    );
    daemon.terminate();
}

async fn log(client: &Client, project: ProjectId) -> Vec<ProjectEvent> {
    let events = envelopes(client, project).await;
    events.into_iter().map(|e| e.event).collect()
}

async fn envelopes(client: &Client, project: ProjectId) -> Vec<Envelope<ProjectEvent>> {
    let page = client
        .request(ReadLog {
            log: LogId::Project(project),
            page: Page::OldestFirst {
                after: None,
                limit: 10_000,
            },
        })
        .await
        .unwrap();
    let LogPage::Project { events } = page else {
        panic!("a project's log")
    };
    events
}
