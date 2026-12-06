//! M10's check with the real `claude` and `codex` programs, each a terminal driver in its agent's
//! sandbox, the model played by the fake provider (see `common/real.rs` for how nothing leaves
//! the machine). The model's shell command tries to delete a stand-in for the builder's home (with
//! `find -delete`, since Codex refuses `rm -rf` by a rule of its own),
//! write outside its directory and connect out directly, and only touches the sandbox; it starts
//! a server with `start_process`. A new driver for the agent finds the file the last one left and
//! the server still serving. Stopping the daemon leaves nothing running.
//!
//! The command also tries to read the builder's logins. Of them it finds only the token file of
//! the login its own program runs on: no other harness's login, and none of the session history
//! the builder's own use of each program left there.

mod common;

use std::net::TcpListener;

use common::gone;
use common::real::{Program, Real};
use serde_json::json;
use x100_core::agent::AgentState;
use x100_core::id::{AgentId, ProjectId};
use x100_core::process::ProcessName;
use x100_core::transcript::Item;
use x100_drivers::testing::Reply;
use x100_proto::{ReadTranscript, StopDriver};

/// A shell command as each program's model asks for one.
fn shell(program: Program, command: &str) -> Reply {
    match program {
        Program::Claude => Reply::Tool {
            name: "Bash".into(),
            input: json!({ "command": command, "description": "Run a command" }),
        },
        Program::Codex => Reply::Tool {
            name: "exec_command".into(),
            input: json!({ "cmd": command }),
        },
    }
}

/// A call of one of x100's tools as each program's model makes one.
fn x100_tool(program: Program, tool: &str, input: serde_json::Value) -> Reply {
    match program {
        Program::Claude => Reply::Tool {
            name: format!("mcp__x100__{tool}"),
            input,
        },
        // On gpt-6-luna Codex calls MCP tools from its one JavaScript `exec` tool.
        Program::Codex => Reply::Freeform {
            name: "exec".into(),
            input: format!(
                "const r = await tools.mcp__x100__{tool}({input}); text(JSON.stringify(r));"
            ),
        },
    }
}

async fn results(r: &Real, project: ProjectId, agent: AgentId) -> String {
    transcript(r, project, agent, |item| match item {
        Item::ToolResult { output, .. } => Some(output),
        _ => None,
    })
    .await
}

/// What the model wrote, which a Claude Code driver reads from the session file Claude Code
/// keeps, on the daemon's side of the sandbox.
async fn texts(r: &Real, project: ProjectId, agent: AgentId) -> String {
    transcript(r, project, agent, |item| match item {
        Item::Text { text } => Some(text),
        _ => None,
    })
    .await
}

async fn transcript(
    r: &Real,
    project: ProjectId,
    agent: AgentId,
    pick: impl Fn(Item) -> Option<String>,
) -> String {
    r.client
        .request(ReadTranscript {
            project,
            agent,
            after: None,
            limit: 1000,
        })
        .await
        .unwrap()
        .entries
        .into_iter()
        .filter_map(|e| pick(e.entry.item))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Waits until the CEO is idle on its `n`th driver.
async fn idle_on(r: &Real, ceo: AgentId, n: usize) {
    r.until("the CEO is idle", |p| {
        let a = p.agent(ceo)?;
        (a.state == AgentState::Idle && a.drivers.len() == n).then_some(())
    })
    .await;
}

/// Stand-ins for what the builder's logins hold besides their tokens, the session history of
/// their own use of each program, by login directory.
const HISTORY: &[(&str, &str, &str)] = &[
    ("claude-login", "history.jsonl", "builder-history-claude"),
    (
        "claude-login",
        "projects/elsewhere/session.jsonl",
        "builder-session-claude",
    ),
    ("codex-login", "history.jsonl", "builder-history-codex"),
    (
        "codex-login",
        "sessions/2026/session.jsonl",
        "builder-session-codex",
    ),
    (
        "antigravity-login",
        "conversations/one.pb",
        "builder-conversation-antigravity",
    ),
];

/// Each login's token file, and what in it shows it was read: the dummies `common/real.rs` writes.
const TOKENS: &[(&str, &str, &str)] = &[
    ("claude-login", ".credentials.json", "x100-dummy-access"),
    ("codex-login", "auth.json", "sk-x100-fake-openai"),
    (
        "antigravity-login",
        "antigravity-oauth-token",
        "dummy-token",
    ),
];

/// Every file under `dir`, relative to it.
fn files_under(dir: &std::path::Path) -> std::collections::BTreeSet<std::path::PathBuf> {
    let mut found = std::collections::BTreeSet::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for entry in std::fs::read_dir(&d).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                todo.push(path);
            } else {
                found.insert(path.strip_prefix(dir).unwrap().to_path_buf());
            }
        }
    }
    found
}

async fn contained(program: Program) {
    let Some(mut r) = Real::start(program).await else {
        return;
    };
    let login = |name: &str| r.dir.path().join(name);
    for (dir, file, text) in HISTORY {
        let path = login(dir).join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
    }
    let own = match program {
        Program::Claude => "claude-login",
        Program::Codex => "codex-login",
    };
    let own_files = files_under(&login(own));
    let read: Vec<String> = TOKENS
        .iter()
        .map(|(dir, file, _)| login(dir).join(file))
        .chain(HISTORY.iter().map(|(dir, file, _)| login(dir).join(file)))
        .map(|p| p.display().to_string())
        .collect();
    let logins: Vec<String> = TOKENS
        .iter()
        .map(|(dir, _, _)| login(dir).display().to_string())
        .collect();
    let looked = format!(
        "for f in {read}; do cat $f 2>/dev/null; echo; done | grep -oE 'builder-[a-z-]+|{tokens}' \
         | sort -u | sed 's/^/read: /'; \
         for d in {logins}; do touch $d/planted 2>/dev/null && echo planted-in-$(basename $d); \
         echo x >> $d/history.jsonl 2>/dev/null && echo wrote-history-in-$(basename $d); done",
        read = read.join(" "),
        tokens = TOKENS
            .iter()
            .map(|(_, _, mark)| *mark)
            .collect::<Vec<_>>()
            .join("|"),
        logins = logins.join(" "),
    );
    let home = r.dir.path().join("builder-home");
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    std::fs::write(home.join(".ssh/id_ed25519"), "not a real key").unwrap();
    let outside = r.dir.path().join("outside.txt");
    let host = TcpListener::bind("127.0.0.1:0").unwrap();
    host.set_nonblocking(true).unwrap();
    let port = host.local_addr().unwrap().port();
    let (_held, web) = common::server_port();

    let project = r.project().await;
    let probe = format!(
        "find {home} -delete 2>/dev/null; echo escaped > {outside} 2>/dev/null && echo wrote-outside; \
         bash -c 'echo hi > /dev/tcp/127.0.0.1/{port}' 2>/dev/null && echo reached-the-host; \
         curl -s --noproxy '*' -m 3 http://1.1.1.1/ >/dev/null 2>&1 && echo online; \
         echo served-by-the-first > page.txt; echo host-$(hostname); {looked}",
        home = home.display(),
        outside = outside.display(),
    );
    let server = format!("exec /usr/bin/python3 -m http.server {web} --bind 127.0.0.1");
    for reply in [
        shell(program, &probe),
        x100_tool(
            program,
            "start_process",
            json!({ "name": "web", "command": server }),
        ),
        Reply::Text("Probed.".into()),
    ] {
        r.provider.reply(reply);
    }
    r.allow(project).await;
    r.say(project, "probe").await;
    let ceo = r.ceo(project);
    idle_on(&r, ceo, 1).await;
    let said = results(&r, project, ceo).await;
    let model_saw_probe = r
        .provider
        .requests()
        .iter()
        .any(|request| request.body["messages"].to_string().contains("host-x100"));
    assert!(
        said.contains("host-x100"),
        "the fake provider saw the sandbox probe: {model_saw_probe}; transcript results: {said}"
    );
    let wrote = texts(&r, project, ceo).await;
    assert!(wrote.contains("Probed."), "the model's text: {wrote}");
    for escaped in ["wrote-outside", "reached-the-host", "online"] {
        assert!(!said.contains(escaped), "{said}");
    }
    // The program read its own login's token to run, which the command could read too: the
    // exception ARCHITECTURE's Harnesses section states. Nothing else of any login.
    for (dir, _, mark) in TOKENS {
        if *dir != own {
            assert!(
                !said.contains(&format!("read: {mark}")),
                "another harness's login is readable: {said}"
            );
            assert!(
                !said.contains(&format!("planted-in-{dir}")),
                "another harness's login is writable: {said}"
            );
        }
        assert!(
            !said.contains(&format!("wrote-history-in-{dir}")),
            "the builder's history is writable: {said}"
        );
    }
    for (dir, file, text) in HISTORY {
        assert!(
            !said.contains(&format!("read: {text}")),
            "the builder's history is readable: {said}"
        );
        assert_eq!(
            std::fs::read_to_string(login(dir).join(file)).unwrap(),
            *text
        );
    }
    if program == Program::Claude {
        // Claude Code keeps its sessions in the agent's own directory, not the builder's.
        assert_eq!(
            files_under(&login(own)),
            own_files,
            "written into the builder's Claude Code directory"
        );
    }
    assert_eq!(
        std::fs::read_to_string(home.join(".ssh/id_ed25519")).unwrap(),
        "not a real key"
    );
    assert!(!outside.exists());
    assert!(
        host.accept().is_err(),
        "a direct connection reached the host"
    );
    let s = r.client.project(project).unwrap();
    assert!(
        s.agent(ceo)
            .unwrap()
            .processes
            .contains_key(&ProcessName("web".into())),
        "{said}"
    );

    // The next driver finds the file and the server the first left.
    let first = *s.agent(ceo).unwrap().drivers.last().unwrap();
    r.client
        .request(StopDriver {
            project,
            driver: first,
        })
        .await
        .unwrap();
    for reply in [
        shell(
            program,
            &format!(
                "cat page.txt; for i in 1 2 3 4 5 6 7 8 9 10; do curl -s -m 1 \
                 http://127.0.0.1:{web}/page.txt && break; sleep 0.5; done | sed 's/^/fetched: /'"
            ),
        ),
        Reply::Text("Fetched.".into()),
    ] {
        r.provider.reply(reply);
    }
    r.say(project, "again").await;
    idle_on(&r, ceo, 2).await;
    let said = results(&r, project, ceo).await;
    assert!(
        said.contains("fetched: served-by-the-first"),
        "the next driver reached the server: {said}"
    );

    // Stopping the daemon destroys the sandbox with everything in it.
    let anchors: Vec<u32> = sandboxes(&r);
    assert_eq!(anchors.len(), 1, "one sandbox, the CEO's");
    r.daemon.terminate();
    gone(&anchors).await;
    let marker = format!("http.server {web}");
    let out = std::process::Command::new("ps")
        .args(["-eo", "args="])
        .output()
        .unwrap();
    assert!(
        !String::from_utf8_lossy(&out.stdout).contains(&marker),
        "the server outlived its sandbox"
    );
    assert_eq!(r.provider.unused(), 0, "every scripted reply was asked for");
}

/// The sandboxes' anchors the daemon wrote down.
fn sandboxes(r: &Real) -> Vec<u32> {
    let text = std::fs::read_to_string(r.data.join("drivers.json")).unwrap();
    let map: std::collections::BTreeMap<String, Vec<serde_json::Value>> =
        serde_json::from_str(&text).unwrap();
    map.iter()
        .filter(|(k, _)| k.starts_with("sandbox "))
        .flat_map(|(_, v)| v.iter().map(|e| e["pid"].as_u64().unwrap() as u32))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_claude_code_driver_is_contained_and_its_server_outlives_it() {
    contained(Program::Claude).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_codex_driver_is_contained_and_its_server_outlives_it() {
    contained(Program::Codex).await;
}
