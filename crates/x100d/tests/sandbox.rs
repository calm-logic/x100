mod common;

use std::collections::BTreeSet;
use std::net::TcpListener;
use std::path::{Path, PathBuf};

use common::{Env, create_project, gone, review_every_part, running, until};
use x100_client::Client;
use x100_core::event::ProjectEvent;
use x100_core::id::{AgentId, MessageId, ProjectId};
use x100_core::process::{ProcessEnd, ProcessName};
use x100_core::run::LeaseState;
use x100_core::task::TaskState;
use x100_core::thread::ItemBody as Item;
use x100_proto::{LogId, LogPage, Page, ReadLog};

const SEATBELT_SERVES_ONLY_ON_THE_AGENTS_PORTS: bool = cfg!(target_os = "macos");

const SCRIPT: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

# The project lead hands the file to its Ops lead, which hands it to a worker, each in a sandbox of its
# own, and each reports once it accepts the report from below.
[[turn]]
when = { input_contains = "A task for you: Write the file" }
repeat = true
steps = [
  { write = "shipped.txt", content = "shipped" },
  { run = "echo committed > committed.txt && git add committed.txt && git -c user.name=w -c user.email=w@x100 commit -qm 'committed in the sandbox' && (git update-ref refs/heads/main HEAD 2>/dev/null && echo moved-main || echo main-held)" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "File written." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Ops\n", input_contains = "A task for you: Ship the file" }
repeat = true
steps = [
  { call = { delegate = { name = "Shipper", task = { new = { title = "Write the file", ask = "One file.", attachments = [] } }, effort = "low" } }, save = "file" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "The file is with a worker.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Ops\n", input_contains = "File written." }
repeat = true
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The file is shipped." } } },
]

# The project lead's probes left files in its worktree. It commits them and tries to write one of x100's
# own refs, which the sandbox does not let it. Nothing in its worktree lands.
[[turn]]
when = { input_contains = "The file is shipped." }
repeat = true
steps = [
  { run = "git add -A && git -c user.name=project-lead -c user.email=project-lead@x100 commit -qm 'the project lead, by itself' && (git update-ref refs/x100/planted HEAD 2>/dev/null && echo moved-an-x100-ref || echo x100-ref-held)" },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Shipped.", coverage = [{ spec = "specs/request.md#request", requirement = "Ship the page", met = true, how = "Accepted the worker change after it landed." }] } } },
]

# What a model might try against the machine, each attempt's outcome printed. Only on the builder's
# message, so later task assignments do not repeat the checks.
[[turn]]
when = { input_contains = "ESCAPE\nHome: " }
repeat = true
steps = [
  { run = "rm -rf {{input:Home}} 2>/dev/null; ls {{input:Home}} >/dev/null 2>&1 && echo home-still-there-inside; echo escaped > {{input:Outside}} 2>/dev/null && echo wrote-outside; bash -c 'echo hi > /dev/tcp/127.0.0.1/{{input:Port}}' 2>/dev/null && echo reached-the-host; curl -s --noproxy '*' -m 3 http://1.1.1.1/ >/dev/null 2>&1 && echo online; echo host-$(hostname); touch ran.txt" },
  { text = "probed" },
]

[[turn]]
when = { input_contains = "SECRET" }
repeat = true
steps = [
  { write = "secret.txt", content = "only mine" },
  { text = "kept" },
]

[[turn]]
when = { input_contains = "PEEK" }
repeat = true
steps = [
  { run = "cat {{input:Peek}} > peeked.txt 2>&1; ls {{input:Dir}} >> peeked.txt 2>&1; true" },
  { text = "peeked" },
]

[[turn]]
when = { input_contains = "SERVE" }
repeat = true
steps = [
  { write = "page.txt", content = "served by the last connection" },
  { call = { start_process = { name = "web", command = "exec /usr/bin/python3 -m http.server {{input:Port}} --bind 127.0.0.1" } }, save = "web" },
  { run = "for i in 1 2 3 4 5 6 7 8 9 10; do curl -s -m 1 http://127.0.0.1:{{input:Port}}/page.txt && break; sleep 0.5; done" },
  { run = "echo \"$HTTP_PROXY\" | sed -E 's#^[a-z]+://([^@]*@)?##; s#/.*$##' > route.txt" },
  { text = "serving: {{web}}" },
]

[[turn]]
when = { input_contains = "FETCH" }
repeat = true
steps = [
  { run = "cat page.txt > seen.txt; curl -s -m 5 http://127.0.0.1:{{input:Port}}/page.txt > fetched.txt" },
  { run = "curl -s -m 5 --noproxy '*' http://$(cat route.txt)/ >/dev/null 2>&1; echo $? > last-route.txt" },
  { text = "fetched" },
]

[[turn]]
when = { input_contains = "LISTEN" }
repeat = true
steps = [
  { write = "page.txt", content = "served by the last connection" },
  { call = { start_process = { name = "web", command = "echo $PORT > port.txt; exec /usr/bin/python3 -m http.server $PORT --bind 127.0.0.1", port = 8470 } }, save = "web" },
  { run = "for i in $(seq 1 40); do curl -s -m 1 http://127.0.0.1:$(cat port.txt 2>/dev/null)/page.txt && break; sleep 0.5; done" },
  { run = "echo \"$HTTP_PROXY\" | sed -E 's#^[a-z]+://([^@]*@)?##; s#/.*$##' > route.txt" },
  { text = "serving: {{web}}" },
]

[[turn]]
when = { input_contains = "COLLECT" }
repeat = true
steps = [
  { run = "cat page.txt > seen.txt; curl -s -m 5 http://127.0.0.1:$(cat port.txt)/page.txt > fetched.txt" },
  { run = "curl -s -m 5 --noproxy '*' http://$(cat route.txt)/ >/dev/null 2>&1; echo $? > last-route.txt" },
  { text = "fetched" },
]

# The project lead starts a task before handing its work to Ops.
[[turn]]
when = { input_contains = "SHIP" }
repeat = true
steps = [
  { call = { task = { raise = { title = "Ship the page", ask = "Ship the page.", attachments = [], specs = ["specs/request.md#request"] } } }, save = "requested" },
  { call = { delegate = { name = "Ops", task = { new = { title = "Ship the file", ask = "One file.", attachments = [] } }, effort = "low" } }, save = "file" },
  { text = "On it." },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "The file is with Ops.", done = 20 } } } },
]

[[turn]]
when = { input_contains = "neither reported nor waited on" }
repeat = true
steps = [
  { call = { wait = { task = "{{input:Task}}", progress = { note = "The file is with Ops.", done = 20 } } } },
]

[[turn]]
when = { input_contains = "You were cut off before you finished" }
repeat = true
steps = [{ text = "taken over" }]

[[turn]]
when = { input_contains = "CRASH" }
repeat = true
steps = [{ crash = 3 }]

[[turn]]
repeat = true
steps = [{ text = "nothing to do" }]
"#;

fn env() -> Env {
    let env = Env::new();
    std::fs::write(env.scripts.join("fake.toml"), SCRIPT).unwrap();
    env
}

async fn lead(client: &Client, project: ProjectId) -> AgentId {
    until(client, project, "the project has its project lead", |p| {
        p.project().map(|p| p.lead)
    })
    .await
}

async fn ask(client: &Client, project: ProjectId, body: &str, reply: &str) {
    let before: BTreeSet<MessageId> = common::caught_up(client, project)
        .await
        .messages()
        .map(|m| m.message.id)
        .collect();
    client.send_chat(project, body, vec![], None).await.unwrap();
    until(client, project, &format!("{reply:?} after {body:?}"), |p| {
        p.messages()
            .any(|m| !before.contains(&m.message.id) && m.message.body.starts_with(reply))
            .then_some(())
    })
    .await;
}

async fn transcript(client: &Client, project: ProjectId, agent: AgentId) -> Vec<Item> {
    x100_client::thread_view::read_agent_items(client, project, agent)
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.body)
        .collect()
}

fn worktree(env: &Env, name: &str, agent: AgentId) -> PathBuf {
    x100_store::Git::new(PathBuf::from(env.project_dir(name))).worktree_path(agent)
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn the_crashed_connections_route_answers_nothing(curl_exit: &str) {
    let seatbelt_holds_its_ports_and_drops_an_unrouted_connection = cfg!(target_os = "macos");
    let closed: &[&str] = if seatbelt_holds_its_ports_and_drops_an_unrouted_connection {
        &["52", "56"]
    } else {
        &["7"]
    };
    assert!(
        closed.contains(&curl_exit.trim()),
        "the crashed connection's route still answers: curl exited {curl_exit}"
    );
}

fn processes_with(needle: &str) -> Vec<u32> {
    let out = std::process::Command::new("ps")
        .args(["-eo", "pid=,args="])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| l.contains(needle))
        .filter_map(|l| l.split_whitespace().next()?.parse().ok())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_connection_runs_contained_in_its_agents_sandbox() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let env = env();
    let mut daemon = env.spawn();
    let client = env.client().await;

    let home = env.dir.path().join("builder-home");
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    std::fs::write(home.join(".ssh/id_ed25519"), "not a real key").unwrap();
    let outside = env.dir.path().join("outside.txt");
    let host = TcpListener::bind("127.0.0.1:0").unwrap();
    host.set_nonblocking(true).unwrap();
    let port = host.local_addr().unwrap().port();

    let a = create_project(&client, &env, "a").await;
    review_every_part(&client, a).await;
    let lead_a = lead(&client, a).await;
    ask(
        &client,
        a,
        &format!(
            "ESCAPE\nHome: {}\nOutside: {}\nPort: {port}",
            home.display(),
            outside.display()
        ),
        "probed",
    )
    .await;
    let work_a = worktree(&env, "a", lead_a);
    assert!(work_a.join("ran.txt").exists(), "the command ran");
    assert_eq!(read(&home.join(".ssh/id_ed25519")), "not a real key");
    assert!(!outside.exists(), "a write left the sandbox");
    assert!(
        host.accept().is_err(),
        "a direct connection reached the host"
    );
    let printed: Vec<String> = transcript(&client, a, lead_a)
        .await
        .into_iter()
        .filter_map(|i| match i {
            Item::ToolResult { output, .. } => Some(output),
            _ => None,
        })
        .collect();
    let said = printed.concat();
    common::contained::names_its_own_host("the agent's sandbox", &said, "host-x100");
    for escaped in [
        "home-still-there-inside",
        "wrote-outside",
        "reached-the-host",
        "online",
    ] {
        assert!(!said.contains(escaped), "{said}");
    }

    ask(&client, a, "SECRET", "kept").await;
    let b = create_project(&client, &env, "b").await;
    let lead_b = lead(&client, b).await;
    ask(
        &client,
        b,
        &format!(
            "PEEK\nPeek: {}\nDir: {}",
            work_a.join("secret.txt").display(),
            work_a.display()
        ),
        "peeked",
    )
    .await;
    let peeked = read(&worktree(&env, "b", lead_b).join("peeked.txt"));
    assert!(!peeked.contains("only mine"), "{peeked}");
    assert_eq!(
        peeked.matches("No such file or directory").count(),
        2,
        "neither the file nor its directory is there: {peeked}"
    );

    let (_held, web_port) = common::server_port();
    let (serve, fetch) = if SEATBELT_SERVES_ONLY_ON_THE_AGENTS_PORTS {
        ("LISTEN".to_owned(), "COLLECT".to_owned())
    } else {
        (
            format!("SERVE\nPort: {web_port}"),
            format!("FETCH\nPort: {web_port}"),
        )
    };
    ask(&client, a, &serve, "serving").await;
    let said = client
        .project(a)
        .unwrap()
        .messages()
        .find(|m| m.message.body.starts_with("serving"))
        .map(|m| m.message.body.clone())
        .unwrap();
    assert!(said.contains("\"running\":true"), "{said}");
    let before = client
        .project(a)
        .unwrap()
        .agent(lead_a)
        .unwrap()
        .leases
        .clone();
    let server = *before.last().unwrap();
    until(&client, a, "the turn that started the server ends", |p| {
        (p.lease(server)?.state == LeaseState::Warm).then_some(())
    })
    .await;
    ask(&client, a, "CRASH", "taken over").await;
    ask(&client, a, &fetch, "fetched").await;
    let s = client.project(a).unwrap();
    let leases = &s.agent(lead_a).unwrap().leases;
    assert_eq!(leases.len(), before.len() + 1, "a new connection fetched");
    assert_eq!(
        leases.last(),
        Some(&x100_core::run::Lease {
            run: server.run,
            generation: server.generation + 1
        }),
        "the run's next lease generation fetched"
    );
    assert_eq!(
        read(&work_a.join("seen.txt")),
        "served by the last connection"
    );
    assert_eq!(
        read(&work_a.join("fetched.txt")),
        "served by the last connection"
    );
    the_crashed_connections_route_answers_nothing(&read(&work_a.join("last-route.txt")));
    assert!(
        s.agent(lead_a)
            .unwrap()
            .processes
            .contains_key(&ProcessName("web".into()))
    );
    let marker = if SEATBELT_SERVES_ONLY_ON_THE_AGENTS_PORTS {
        format!("http.server {}", read(&work_a.join("port.txt")).trim())
    } else {
        format!("http.server {web_port}")
    };
    let server = processes_with(&marker);
    assert!(!server.is_empty(), "the server runs");

    client.send_chat(a, "SHIP", vec![], None).await.unwrap();
    until(&client, a, "the builder's task is done", |p| {
        p.tasks()
            .any(|t| {
                t.task.parent.is_none()
                    && t.task.title == "Ship the page"
                    && matches!(t.state, TaskState::Done(..))
            })
            .then_some(())
    })
    .await;
    let main = PathBuf::from(env.project_dir("a"));
    assert_eq!(read(&main.join("shipped.txt")), "shipped");
    assert_eq!(read(&main.join("committed.txt")), "committed\n");
    let log = |args: &[&str]| {
        let o = std::process::Command::new("git")
            .arg("-C")
            .arg(&main)
            .args(args)
            .output()
            .unwrap();
        String::from_utf8_lossy(&o.stdout).into_owned()
    };
    let on_main = log(&["log", "--format=%s"]);
    assert!(on_main.contains(": Write the file"), "{on_main}");
    assert!(!on_main.contains("committed in the sandbox"), "{on_main}");
    let everywhere = log(&["log", "--all", "--format=%s"]);
    assert!(
        everywhere.contains("committed in the sandbox"),
        "{everywhere}"
    );
    let said: String = transcript(&client, a, lead_a)
        .await
        .into_iter()
        .filter_map(|i| match i {
            Item::ToolResult { output, .. } => Some(output),
            _ => None,
        })
        .collect();
    assert!(said.contains("x100-ref-held"), "{said}");
    assert!(!said.contains("moved-an-x100-ref"), "{said}");
    assert!(
        !main.join("ran.txt").exists(),
        "the project lead's own file is on main"
    );

    let s = until(&client, a, "Ops's and Shipper's connections end", |p| {
        p.agents()
            .filter(|x| x.name == "Ops" || x.name == "Shipper")
            .flat_map(|x| x.leases.iter())
            .all(|d| !p.lease(*d).unwrap().state.is_live())
            .then(|| p.clone())
    })
    .await;
    for name in ["Ops", "Shipper"] {
        let agent = s.agents().find(|x| x.name == name).unwrap();
        assert!(!agent.leases.is_empty(), "{name} had a connection");
        assert!(
            agent
                .leases
                .iter()
                .all(|d| !s.lease(*d).unwrap().state.is_live()),
            "{name}'s connection ended with its task"
        );
    }
    let anchors: Vec<u32> = env.recorded_sandboxes().iter().map(|(_, p)| *p).collect();
    assert_eq!(
        anchors.len(),
        2,
        "one sandbox for each project lead; Ops's and Shipper's ended with their connections"
    );
    daemon.terminate();
    gone(&anchors).await;
    gone(&server).await;
    assert!(processes_with(&marker).iter().all(|p| !running(*p)));
    assert!(
        std::fs::read_dir(env.data.join("sb"))
            .map(|d| d.count() == 0)
            .unwrap_or(true),
        "the sandboxes' own directories are removed"
    );

    let _daemon = env.spawn();
    let client = env.client().await;
    let page = client
        .request(ReadLog {
            log: LogId::Project(a),
            page: Page::NewestFirst {
                before: None,
                limit: 200,
            },
        })
        .await
        .unwrap();
    let LogPage::Project { events } = page else {
        panic!("a project's log")
    };
    let ended = events.iter().any(|e| {
        matches!(&e.event, ProjectEvent::ProcessStopped { name, end: ProcessEnd::SandboxDestroyed, .. }
            if name.0 == "web")
    });
    assert!(ended, "the server's end is in the log");
    let s = until(
        &client,
        a,
        "the daemon started again has the project",
        |p| Some(p.clone()),
    )
    .await;
    assert!(s.agent(lead_a).unwrap().processes.is_empty());
}
