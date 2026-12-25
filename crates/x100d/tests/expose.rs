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
  { call = { start_process = { name = "web", command = "exec /usr/bin/python3 -c \"import http.server as h; import os; h.HTTPServer(('127.0.0.1', int(os.environ['PORT'])), h.SimpleHTTPRequestHandler).handle_request()\"", port = 8000 } }, save = "web" },
  { text = "serving at {{web.address}}" },
]

[[turn]]
when = { input_contains = "SERVE" }
repeat = true
steps = [
  { write = "page.txt", content = "served for {{input:Who}}" },
  { call = { start_process = { name = "web", command = "echo $PORT >port.txt; exec /usr/bin/python3 -m http.server $PORT --bind 127.0.0.1", port = 8000 } }, save = "web" },
  { text = "serving at {{web.address}}" },
]

[[turn]]
when = { input_contains = "STOP" }
repeat = true
steps = [
  { call = { stop_process = { name = "web" } } },
  { text = "stopped" },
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
    let lead = common::until(client, id, "the level is set", |s| {
        let p = s.project()?;
        (p.settings.ask_me_about == level).then_some(p.lead)
    })
    .await;
    (id, lead)
}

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

async fn serve(client: &Client, project: ProjectId, body: &str) -> SocketAddr {
    let said = ask(client, project, body, "serving at").await;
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

async fn until(client: &Client, project: ProjectId, what: &str, f: impl Fn(&ProjectState) -> bool) {
    common::until(client, project, what, |p| f(p).then_some(())).await;
}

fn serving(s: &ProjectState) -> bool {
    s.project()
        .and_then(|p| s.agent(p.lead))
        .is_some_and(|a| !a.processes.is_empty())
}

fn preview(s: &ProjectState) -> Option<String> {
    s.project()?.preview.clone()
}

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

async fn closed(at: SocketAddr) {
    for _ in 0..200 {
        if tokio::net::TcpStream::connect(at).await.is_err() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{at} still takes connections");
}

async fn listening_on(port: u16) -> Vec<IpAddr> {
    let hung = std::time::Instant::now() + common::HUNG;
    loop {
        let on_port: Vec<IpAddr> = listening(None)
            .into_iter()
            .filter(|a| a.port() == port)
            .map(|a| a.ip())
            .collect();
        if !on_port.is_empty() {
            return on_port;
        }
        assert!(
            std::time::Instant::now() < hung,
            "hung: nothing listens on port {port}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn loopback_only(at: SocketAddr) {
    assert_eq!(at.ip(), IpAddr::from(Ipv4Addr::LOCALHOST));
    let on_port = listening_on(at.port()).await;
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
    assert_eq!(on_port, [IpAddr::from(Ipv4Addr::LOCALHOST)]);
}

#[cfg(target_os = "macos")]
fn listening(pid: Option<u32>) -> BTreeSet<SocketAddr> {
    let mut lsof = std::process::Command::new("/usr/sbin/lsof");
    lsof.args(["-nP", "-a", "-iTCP", "-sTCP:LISTEN", "-Ftn"]);
    if let Some(pid) = pid {
        lsof.args(["-p", &pid.to_string()]);
    }
    let out = lsof.output().expect("lsof runs");
    let mut v4 = true;
    let mut found = BTreeSet::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        if let Some(kind) = line.strip_prefix('t') {
            v4 = kind == "IPv4";
        }
        found.extend(line.strip_prefix('n').and_then(|name| lsof_addr(v4, name)));
    }
    found
}

#[cfg(target_os = "macos")]
fn lsof_addr(v4: bool, name: &str) -> Option<SocketAddr> {
    let (host, port) = name.rsplit_once(':')?;
    let ip: IpAddr = match host {
        "*" if v4 => Ipv4Addr::UNSPECIFIED.into(),
        "*" => std::net::Ipv6Addr::UNSPECIFIED.into(),
        host => host.trim_matches(['[', ']']).parse().ok()?,
    };
    Some(SocketAddr::new(ip, port.parse().ok()?))
}

#[cfg(not(target_os = "macos"))]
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_an_agent_exposes_answers_on_the_builders_loopback_until_its_process_ends() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let env = env();
    let mut daemon = spawn(&env);
    let client = env.client().await;
    let (a, lead_a) = project(&client, &env, "a", AskMeAbout::MediumAndUp).await;
    let (b, _) = project(&client, &env, "b", AskMeAbout::MediumAndUp).await;

    let at_a = serve(&client, a, "SERVE\nWho: a").await;
    let at_b = serve(&client, b, "SERVE ONCE\nWho: b").await;
    assert_ne!(at_a.port(), at_b.port());
    loopback_only(at_a).await;
    loopback_only(at_b).await;
    assert_eq!(fetch(&client, a, at_a, "/page.txt").await, "served for a");
    let s = state(&client, a);
    assert_eq!(preview(&s), Some(format!("http://{at_a}")));
    let exposed = s.agent(lead_a).unwrap().processes[&web()].exposed.unwrap();
    let listened = fetch(&client, a, at_a, "/port.txt").await;
    assert_eq!(exposed.port.to_string(), listened.trim());
    assert_eq!(exposed.address, at_a);
    #[cfg(target_os = "linux")]
    assert_eq!(exposed.port, 8000);

    ask(&client, a, "STOP", "stopped").await;
    closed(at_a).await;
    until(&client, a, "a's preview is cleared", |s| {
        preview(s).is_none()
    })
    .await;

    assert_eq!(
        fetch(&client, b, at_b, "/page.txt").await,
        "served once for b"
    );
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn at_every_decision_nothing_listens_until_the_builder_approves() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let env = env();
    let daemon = spawn(&env);
    let client = env.client().await;
    let (p, lead) = project(&client, &env, "held", AskMeAbout::EveryDecision).await;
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
    assert!(s.agent(lead).unwrap().processes.is_empty());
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
        s.agent(lead)
            .is_some_and(|a| a.processes.get(&web()).is_some_and(|w| w.exposed.is_some()))
    })
    .await;
    let s = state(&client, p);
    let at = s.agent(lead).unwrap().processes[&web()]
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
