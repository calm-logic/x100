//! A server an agent runs in its sandbox, reached from the builder's machine, through the daemon
//! as a child process on the fake harness and the fake clock, with real sandboxes.
//!
//! - `start_process` with a port answers with an address on 127.0.0.1 where the server answers,
//!   and nowhere else; the project's preview is that address. Two projects serving the same port
//!   in their sandboxes get different addresses.
//! - The address closes, and the preview is cleared, when the process is stopped, when it exits by
//!   itself, and when its sandbox ends with the daemon, stopped or killed. A daemon started again
//!   shows no preview: the server went with its sandbox, so nothing would answer there.
//! - At "Every decision" the call waits for the builder and nothing listens until it is approved.

mod common;

use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::path::Path;
use std::time::Duration;

use common::{DaemonProc, Env, create_project};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use x100_client::Client;
use x100_core::action::{ActionState, AskMeAbout, Decision, Request};
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, MessageId, ProjectId};
use x100_core::process::{ProcessEnd, ProcessName};
use x100_core::project::SettingChange;
use x100_core::tool::ToolCall;
use x100_proto::{ChangeProjectSetting, DecideAction, LogId, LogPage, Page, ReadLog};

const SCRIPT: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

# A server that answers one request and exits.
[[turn]]
when = { input_contains = "SERVE ONCE" }
repeat = true
steps = [
  { write = "page.txt", content = "served once for {{input:Who}}" },
  { call = { start_process = { name = "web", command = "exec /usr/bin/python3 -c \"import http.server as h; h.HTTPServer(('127.0.0.1', 8000), h.SimpleHTTPRequestHandler).handle_request()\"", port = 8000 } }, save = "web" },
  { call = { message = { to = "builder", body = "serving at {{web.address}}", attachments = [] } } },
]

[[turn]]
when = { input_contains = "SERVE" }
repeat = true
steps = [
  { write = "page.txt", content = "served for {{input:Who}}" },
  { call = { start_process = { name = "web", command = "exec /usr/bin/python3 -m http.server 8000 --bind 127.0.0.1", port = 8000 } }, save = "web" },
  { call = { message = { to = "builder", body = "serving at {{web.address}}", attachments = [] } } },
]

[[turn]]
when = { input_contains = "STOP" }
repeat = true
steps = [
  { call = { stop_process = { name = "web" } } },
  { call = { message = { to = "builder", body = "stopped", attachments = [] } } },
]

[[turn]]
repeat = true
steps = [{ text = "nothing to do" }]
"#;

fn spawn(env: &Env) -> DaemonProc {
    let mut args = env.daemon_args(Path::new(env!("CARGO_BIN_EXE_x100d-fake-harness")));
    args.extend(["--fake-clock".into(), "1794000000000".into()]);
    DaemonProc::spawn(args)
}

fn env() -> Env {
    let env = Env::new();
    std::fs::write(env.scripts.join("fake.toml"), SCRIPT).unwrap();
    env
}

async fn project(
    client: &Client,
    env: &Env,
    name: &str,
    level: AskMeAbout,
) -> (ProjectId, AgentId) {
    let id = create_project(client, env, name).await;
    client
        .request(ChangeProjectSetting {
            project: id,
            change: SettingChange::AskMeAbout(level),
        })
        .await
        .expect("the level is set");
    let ceo = common::until(client, id, "the level is set", |s| {
        let p = s.project()?;
        (p.settings.ask_me_about == level).then_some(p.ceo)
    })
    .await;
    (id, ceo)
}

/// Sends `body` and returns the CEO's next message that starts with `reply`. Under the fake clock
/// ids do not grow with time, so a new message is told apart by its id, not its place.
async fn ask(client: &Client, project: ProjectId, body: &str, reply: &str) -> String {
    let before: BTreeSet<MessageId> = client
        .project(project)
        .map(|p| p.messages().map(|m| m.message.id).collect())
        .unwrap_or_default();
    client.send_chat(project, body, vec![], None).await.unwrap();
    common::until(client, project, &format!("{reply:?} after {body:?}"), |p| {
        p.messages()
            .find(|m| !before.contains(&m.message.id) && m.message.body.starts_with(reply))
            .map(|m| m.message.body.clone())
    })
    .await
}

/// The address in the CEO's "serving at" message.
async fn serve(client: &Client, project: ProjectId, body: &str) -> SocketAddr {
    let said = ask(client, project, body, "serving at").await;
    // The message comes mid-turn. A daemon stopped before the turn ends gives its items to the
    // next driver, which would start the server again after the restart.
    common::until(
        client,
        project,
        "the turn that started the server ends",
        |p| (!common::working(p)).then_some(()),
    )
    .await;
    let url = said.trim_start_matches("serving at ");
    url.strip_prefix("http://")
        .and_then(|a| a.parse().ok())
        .unwrap_or_else(|| panic!("not an address: {said}"))
}

fn state(client: &Client, project: ProjectId) -> ProjectState {
    client.project(project).unwrap()
}

/// Waits until the project's state satisfies `f`.
async fn until(client: &Client, project: ProjectId, what: &str, f: impl Fn(&ProjectState) -> bool) {
    common::until(client, project, what, |p| f(p).then_some(())).await;
}

/// Whether the chief has a process the daemon records as running.
fn serving(s: &ProjectState) -> bool {
    s.project()
        .and_then(|p| s.agent(p.ceo))
        .is_some_and(|a| !a.processes.is_empty())
}

fn preview(s: &ProjectState) -> Option<String> {
    s.project()?.preview.clone()
}

/// The body of `path` at `at`, once the server behind it answers. Nothing says when a server is
/// ready, so it asks again while the daemon still has a process exposed there; one that ended
/// without answering fails at once.
async fn fetch(client: &Client, project: ProjectId, at: SocketAddr, path: &str) -> String {
    let hung = std::time::Instant::now() + common::HUNG;
    loop {
        if let Some(body) = get(at, path).await {
            return body;
        }
        let exposed = common::caught_up(client, project).await.agents().any(|a| {
            a.processes
                .values()
                .any(|w| w.exposed.is_some_and(|e| e.address == at))
        });
        assert!(
            exposed,
            "nothing answered at {at}{path}, and nothing is exposed there now"
        );
        assert!(
            std::time::Instant::now() < hung,
            "hung: nothing answers at {at}{path}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn get(at: SocketAddr, path: &str) -> Option<String> {
    let mut s = tokio::net::TcpStream::connect(at).await.ok()?;
    s.write_all(format!("GET {path} HTTP/1.0\r\nHost: x\r\n\r\n").as_bytes())
        .await
        .ok()?;
    let mut answer = String::new();
    s.read_to_string(&mut answer).await.ok()?;
    answer
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.to_owned())
}

/// Waits until nothing takes connections at `at`.
async fn closed(at: SocketAddr) {
    for _ in 0..200 {
        if tokio::net::TcpStream::connect(at).await.is_err() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{at} still takes connections");
}

/// The address is on the loopback only: the machine's own address on its network does not answer
/// at that port, and every socket listening on it is bound to 127.0.0.1.
async fn loopback_only(at: SocketAddr) {
    assert_eq!(at.ip(), IpAddr::from(Ipv4Addr::LOCALHOST));
    let udp = UdpSocket::bind("0.0.0.0:0").unwrap();
    udp.connect("1.1.1.1:80").unwrap();
    let host_ip = udp.local_addr().unwrap().ip();
    assert!(
        tokio::net::TcpStream::connect((host_ip, at.port()))
            .await
            .is_err(),
        "{host_ip}:{} answered",
        at.port()
    );
    let on_port: Vec<IpAddr> = listening(None)
        .into_iter()
        .filter(|a| a.port() == at.port())
        .map(|a| a.ip())
        .collect();
    assert_eq!(on_port, [IpAddr::from(Ipv4Addr::LOCALHOST)]);
}

/// The listening TCP sockets in this machine's network, or only `pid`'s, read from `/proc`.
fn listening(pid: Option<u32>) -> BTreeSet<SocketAddr> {
    let owned: Option<BTreeSet<String>> = pid.map(|pid| {
        std::fs::read_dir(format!("/proc/{pid}/fd"))
            .map(|d| {
                d.flatten()
                    .filter_map(|e| std::fs::read_link(e.path()).ok())
                    .filter_map(|l| {
                        let l = l.to_string_lossy().into_owned();
                        Some(l.strip_prefix("socket:[")?.strip_suffix(']')?.to_owned())
                    })
                    .collect()
            })
            .unwrap_or_default()
    });
    let mut found = BTreeSet::new();
    for (table, v4) in [("/proc/net/tcp", true), ("/proc/net/tcp6", false)] {
        let text = std::fs::read_to_string(table).unwrap_or_default();
        for line in text.lines().skip(1) {
            let f: Vec<&str> = line.split_whitespace().collect();
            let (Some(local), Some(state), Some(inode)) = (f.get(1), f.get(3), f.get(9)) else {
                continue;
            };
            if *state != "0A" || owned.as_ref().is_some_and(|o| !o.contains(*inode)) {
                continue;
            }
            let Some((ip, port)) = local.split_once(':') else {
                continue;
            };
            let Ok(port) = u16::from_str_radix(port, 16) else {
                continue;
            };
            // The table prints each 32-bit word of the address as the host reads it from memory.
            let words: Vec<[u8; 4]> = (0..ip.len() / 8)
                .filter_map(|i| u32::from_str_radix(&ip[i * 8..i * 8 + 8], 16).ok())
                .map(u32::to_ne_bytes)
                .collect();
            let ip: IpAddr = if v4 {
                Ipv4Addr::from(words[0]).into()
            } else {
                let bytes: [u8; 16] = words.concat().try_into().unwrap();
                std::net::Ipv6Addr::from(bytes).into()
            };
            found.insert(SocketAddr::new(ip, port));
        }
    }
    found
}

async fn events(client: &Client, project: ProjectId) -> Vec<ProjectEvent> {
    let page = client
        .request(ReadLog {
            log: LogId::Project(project),
            page: Page::NewestFirst {
                before: None,
                limit: 1000,
            },
        })
        .await
        .unwrap();
    let LogPage::Project { events } = page else {
        panic!("a project's log")
    };
    events.into_iter().rev().map(|e| e.event).collect()
}

fn ended_with(events: &[ProjectEvent], end: ProcessEnd) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, ProjectEvent::ProcessStopped { name, end: how, .. } if name.0 == "web" && *how == end))
        .count()
}

fn web() -> ProcessName {
    ProcessName("web".into())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_an_agent_exposes_answers_on_the_builders_loopback_until_its_process_ends() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let env = env();
    let mut daemon = spawn(&env);
    let client = env.client().await;
    let (a, ceo_a) = project(&client, &env, "a", AskMeAbout::MediumAndUp).await;
    let (b, _) = project(&client, &env, "b", AskMeAbout::MediumAndUp).await;

    // Both serve port 8000 in their own sandboxes.
    let at_a = serve(&client, a, "SERVE\nWho: a").await;
    let at_b = serve(&client, b, "SERVE ONCE\nWho: b").await;
    assert_ne!(at_a.port(), at_b.port());
    loopback_only(at_a).await;
    loopback_only(at_b).await;
    assert_eq!(fetch(&client, a, at_a, "/page.txt").await, "served for a");
    let s = state(&client, a);
    assert_eq!(preview(&s), Some(format!("http://{at_a}")));
    let exposed = s.agent(ceo_a).unwrap().processes[&web()].exposed.unwrap();
    assert_eq!((exposed.port, exposed.address), (8000, at_a));

    // Stopped: the address closes and the preview goes.
    ask(&client, a, "STOP", "stopped").await;
    closed(at_a).await;
    until(&client, a, "a's preview is cleared", |s| {
        preview(s).is_none()
    })
    .await;

    // Exited by itself after its one request: the end is recorded, the address closes and the
    // preview goes.
    assert_eq!(
        fetch(&client, b, at_b, "/page.txt").await,
        "served once for b"
    );
    // Its end comes with nothing else working: the daemon records it once the process exits,
    // so the wait lasts while the daemon still has it running.
    common::until_while(
        &client,
        b,
        "b's server is recorded as ended",
        |s| common::working(s) || serving(s),
        |s| (preview(s).is_none() && !serving(s)).then_some(()),
    )
    .await;
    closed(at_b).await;
    let log = events(&client, b).await;
    assert_eq!(ended_with(&log, ProcessEnd::Exited { code: Some(0) }), 1);
    assert!(log.iter().any(
        |e| matches!(e, ProjectEvent::PortExposed { exposed, .. } if exposed.address == at_b)
    ));

    // With the sandbox, when the daemon stops.
    let at_a = serve(&client, a, "SERVE\nWho: a-again").await;
    assert_eq!(
        fetch(&client, a, at_a, "/page.txt").await,
        "served for a-again"
    );
    daemon.terminate();
    closed(at_a).await;
    let mut daemon = spawn(&env);
    let client = env.client().await;
    until(&client, a, "a has no preview after a restart", |s| {
        s.project().is_some() && preview(s).is_none()
    })
    .await;
    assert_eq!(
        ended_with(&events(&client, a).await, ProcessEnd::SandboxDestroyed),
        1
    );

    // And when the daemon is killed, the next one records the end and clears the preview.
    let at_b = serve(&client, b, "SERVE\nWho: b-again").await;
    assert_eq!(
        fetch(&client, b, at_b, "/page.txt").await,
        "served for b-again"
    );
    daemon.kill9();
    closed(at_b).await;
    let _daemon = spawn(&env);
    let client = env.client().await;
    until(&client, b, "b has no preview after a crash", |s| {
        s.project().is_some() && preview(s).is_none()
    })
    .await;
    assert_eq!(
        ended_with(&events(&client, b).await, ProcessEnd::SandboxDestroyed),
        1
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn at_every_decision_nothing_listens_until_the_builder_approves() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let env = env();
    let daemon = spawn(&env);
    let client = env.client().await;
    let (p, ceo) = project(&client, &env, "held", AskMeAbout::EveryDecision).await;
    client
        .send_chat(p, "SERVE\nWho: builder", vec![], None)
        .await
        .unwrap();
    let held = common::until(&client, p, "the start is held", |s| {
        s.actions().find_map(|a| {
            let starts = matches!(
                &a.action.request,
                Request::Tool {
                    call: ToolCall::StartProcess {
                        port: Some(8000),
                        ..
                    },
                    ..
                }
            );
            (starts && a.state == ActionState::Held).then_some(a.action.id)
        })
    })
    .await;
    let while_held = listening(Some(daemon.pid()));
    let s = state(&client, p);
    assert!(s.agent(ceo).unwrap().processes.is_empty());
    assert!(preview(&s).is_none());

    client
        .request(DecideAction {
            project: p,
            action: held,
            decision: Decision::Approved,
        })
        .await
        .expect("the decision is taken");
    until(&client, p, "the approved start is carried out", |s| {
        s.agent(ceo)
            .is_some_and(|a| a.processes.get(&web()).is_some_and(|w| w.exposed.is_some()))
    })
    .await;
    let s = state(&client, p);
    let at = s.agent(ceo).unwrap().processes[&web()]
        .exposed
        .unwrap()
        .address;
    assert!(
        !while_held.contains(&at),
        "{at} was listening before the approval: {while_held:?}"
    );
    assert_eq!(preview(&s), Some(format!("http://{at}")));
    assert_eq!(
        fetch(&client, p, at, "/page.txt").await,
        "served for builder"
    );
    loopback_only(at).await;
}
