mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::{DaemonProc, Env, create_project};
use x100_client::Client;
use x100_core::comment::{Said, Target};
use x100_core::id::ProjectId;
use x100_core::project::SettingChange;
use x100_core::review::{CheckCommand, CheckRun};

const CHECKED: Duration = Duration::from_secs(240);

const SCRIPT: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "A task for you: Write the site" }
repeat = true
steps = [
  { write = "site.html", content = "<p>Fernleaf</p>" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Site written.", no_evidence = "This test has no browser." } } },
]

[[turn]]
when = { input_contains = "A message from the builder." }
steps = [
  { call = { task = { raise = { title = "One page", ask = "One page.", attachments = [], specs = ["specs/request.md#request"] } } }, save = "requested" },
  { call = { delegate = { name = "Tech", task = { new = { title = "Build the site", ask = "One page.", attachments = [] } }, effort = "low" } }, save = "site" },
  { text = "set up" },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "The site is with Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A task for you: Build the site" }
steps = [
  { call = { delegate = { name = "Site", task = { new = { title = "Write the site", ask = "One page.", attachments = [] } }, effort = "low" } }, save = "site" },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "The site is delegated.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A review of" }
repeat = true
steps = [
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Waiting for the check.", done = 80 } } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"#;

struct Outside {
    home: PathBuf,
    secret: PathBuf,
    file: PathBuf,
    host: std::net::TcpListener,
}

fn outside(env: &Env) -> Outside {
    let home = env.dir.path().join("builder-home");
    std::fs::create_dir_all(&home).unwrap();
    let secret = home.join("secret.txt");
    std::fs::write(&secret, "not for the check").unwrap();
    let host = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    host.set_nonblocking(true).unwrap();
    Outside {
        home,
        secret,
        file: env.dir.path().join("outside.txt"),
        host,
    }
}

fn worktrees(env: &Env) -> PathBuf {
    Path::new(&env.project_dir("site")).join(".x100/worktrees")
}

fn probe(env: &Env, o: &Outside, network: bool) -> String {
    let resolver = if network {
        "echo resolver $(grep -c nameserver /etc/resolv.conf 2>&1); "
    } else {
        ""
    };
    let reach = if common::contained::MACOS_HAS_NO_PROC {
        common::contained::outward_probe()
    } else {
        "echo interfaces $(tail -n +3 /proc/net/dev | grep -cv ' lo:')".to_owned()
    };
    format!(
        "{resolver}cat {secret} >/dev/null 2>&1 && echo read-home; \
         for w in {worktrees}/*; do echo x > \"$w/from-check\"; done 2>/dev/null && echo wrote-a-worktree; \
         {{ echo x > {file}; }} 2>/dev/null && echo wrote-outside; \
         echo x > scratch.txt && echo wrote-scratch; \
         bash -c 'exec 3<>/dev/tcp/127.0.0.1/{port}' 2>/dev/null && echo reached-host; \
         test \"$HOME\" = \"{home}\" && echo builders-home; \
         {reach}",
        secret = o.secret.display(),
        worktrees = worktrees(env).display(),
        file = o.file.display(),
        port = o.host.local_addr().unwrap().port(),
        home = o.home.display(),
    )
}

fn first_check(s: &x100_proto::Snapshot, project: ProjectId) -> Option<CheckRun> {
    let p = s.projects.get(&project)?;
    p.tasks().find_map(|t| {
        p.thread(Target::Task(t.task.id))?
            .iter()
            .find_map(|e| match &e.said {
                Said::Check(r) => Some(r.clone()),
                _ => None,
            })
    })
}

async fn checked(env: &Env, client: &Client, command: String, network: bool) -> CheckRun {
    let project = create_project(client, env, "site").await;
    client
        .change_setting(project, SettingChange::MergeReview(Some(false)))
        .await
        .unwrap();
    client
        .change_setting(
            project,
            SettingChange::Check(Some(CheckCommand {
                command,
                dir: "".into(),
                limit: Duration::from_secs(60),
                network,
            })),
        )
        .await
        .unwrap();
    client
        .send_chat(project, "Ship it", vec![], None)
        .await
        .unwrap();
    client
        .wait_for(CHECKED, |s| first_check(s, project))
        .await
        .expect("the merge into main runs the check")
}

fn spawn(env: &Env, o: &Outside) -> DaemonProc {
    std::fs::write(env.scripts.join("fake.toml"), SCRIPT).unwrap();
    DaemonProc::spawn_adding(
        env.daemon_args(Path::new(env!("CARGO_BIN_EXE_x100d-fake-harness"))),
        &[("HOME", o.home.display().to_string())],
    )
}

fn lines(run: &CheckRun) -> Vec<&str> {
    run.output.lines().collect()
}

fn wrote_no_worktree(env: &Env) {
    let written: Vec<_> = std::fs::read_dir(worktrees(env))
        .unwrap()
        .flatten()
        .filter(|w| w.path().join("from-check").exists())
        .collect();
    assert!(written.is_empty(), "the check wrote into {written:?}");
    assert!(std::fs::read_dir(worktrees(env)).unwrap().count() > 0);
}

async fn started() -> Option<(Env, Outside, DaemonProc, Client)> {
    if common::available::skip_without_sandbox() {
        return None;
    }
    let env = Env::new();
    let o = outside(&env);
    let daemon = spawn(&env, &o);
    let client = env.client().await;
    Some((env, o, daemon, client))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_check_runs_contained_with_no_home_no_writes_outside_its_copy_and_no_network() {
    let Some((env, o, mut daemon, client)) = started().await else {
        return;
    };
    let run = checked(&env, &client, probe(&env, &o, false), false).await;
    if common::contained::MACOS_HAS_NO_PROC {
        assert_eq!(lines(&run).first(), Some(&"wrote-scratch"), "{run:?}");
        assert_eq!(lines(&run).len(), 2, "{run:?}");
        common::contained::reaches_no_network("the check", &run.output);
    } else {
        assert_eq!(lines(&run), ["wrote-scratch", "interfaces 0"], "{run:?}");
    }
    assert!(!o.file.exists(), "the check wrote outside its copy");
    assert!(o.host.accept().is_err(), "the check reached the host");
    wrote_no_worktree(&env);
    daemon.terminate();
}

#[cfg(not(target_os = "macos"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_check_given_the_network_reaches_it_and_is_otherwise_contained_as_before() {
    let Some((env, o, mut daemon, client)) = started().await else {
        return;
    };
    let run = checked(&env, &client, probe(&env, &o, true), true).await;
    let nameservers = std::fs::read_to_string("/etc/resolv.conf")
        .unwrap()
        .lines()
        .filter(|l| l.contains("nameserver"))
        .count();
    assert!(nameservers > 0, "the host has a resolver to share");
    let out = lines(&run);
    assert_eq!(
        out[..3],
        [
            format!("resolver {nameservers}").as_str(),
            "wrote-scratch",
            "reached-host"
        ],
        "{run:?}"
    );
    assert_eq!(out.len(), 4, "{run:?}");
    assert_ne!(out[3], "interfaces 0", "{run:?}");
    assert!(out[3].starts_with("interfaces "), "{run:?}");
    assert!(!o.file.exists(), "the check wrote outside its copy");
    wrote_no_worktree(&env);
    daemon.terminate();
}

#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn seatbelt_refuses_a_check_the_network() {
    let Some((env, o, mut daemon, client)) = started().await else {
        return;
    };
    let run = checked(&env, &client, probe(&env, &o, true), true).await;
    let x100_core::review::CheckOutcome::CouldNotRun { why } = &run.outcome else {
        panic!("Seatbelt ran a check given the network: {run:?}");
    };
    assert!(
        why.contains("Seatbelt gives a sandbox none of the host's network"),
        "{why}"
    );
    assert!(run.output.is_empty(), "{run:?}");
    assert!(!o.file.exists(), "the check wrote outside its copy");
    wrote_no_worktree(&env);
    daemon.terminate();
}
