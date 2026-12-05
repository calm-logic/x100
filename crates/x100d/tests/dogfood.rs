//! R12's check, its first part, through the daemon as a child process on the fake harness: x100
//! builds a Rust workspace of its own repository's shape.
//!
//! - The repository opens as a project on its existing folder: its history, branches, remote,
//!   ignored and uncommitted files are as before, nothing is pushed, and the log says what x100
//!   added.
//! - The project's sandbox setup shows the Rust toolchain read-only and tells cargo where it is;
//!   a path that would show cargo's credentials is refused, or that leads to them by a link, and
//!   the credentials beside what is shown cannot be seen inside.
//! - A scripted worker builds and tests the workspace inside its sandbox, with no network but
//!   loopback, and what it printed is cargo's own output.
//! - Its start pack carries the repository's `AGENTS.md`.
//! - With a check command before every merge, its change reaches its lead's branch with the
//!   check's output in its task's thread, the merge into main is gated the same way, and the
//!   worker's build output is gone from its worktree once its work has merged.
//!
//! `standin` is a one-crate workspace, so the test takes seconds. `x100s_own_repository_by_hand`
//! runs the same on a clone of this repository, which takes many minutes and tens of gigabytes:
//! it is run by hand, with `X100_DOGFOOD_CLONE` naming the clone and `X100_DOGFOOD_DATA` a
//! short path for the daemon's data.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use common::{DaemonProc, Env, WAIT, dump};
use x100_client::Client;
use x100_core::comment::{Said, Target};
use x100_core::event::ProjectEvent;
use x100_core::id::{AgentId, ProjectId};
use x100_core::project::{Added, SettingChange};
use x100_core::review::{CheckCommand, CheckGates, CheckOutcome, CheckRun, MergeReview};
use x100_core::sandbox::SandboxSetup;
use x100_core::task::TaskState;
use x100_core::transcript::Item;
use x100_proto::{CreateProject, ListProjects, ReadFile, ReadStartPack, ReadTranscript};

const SCRIPT: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "A task for you: Change and check" }
steps = [
  CHANGE
  { run = "WORK" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Changed, built and tested." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Report on: " }
repeat = true
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "The change's merge is checked.", done = 80 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "It landed on main." }
repeat = true
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The change is in." } } },
]

[[turn]]
when = { input_contains = "A message from the builder." }
steps = [
  { call = { write_spec = { spec = "brd", status = "draft", body = "Business requirements\n## Request\nx100 builds x100." } } },
  { call = { raise_task = { title = "Ship it", ask = "One change.", attachments = [], serves = { spec = "brd", section = "Request" } } }, save = "requested" },
  { call = { start_task = { task = "{{requested.task}}" } } },
  { call = { write_spec = { spec = "brd", status = "draft", body = "- BRD-1: x100 builds x100." } } },
  { call = { write_spec = { spec = "prd", status = "draft", body = "- PRD-1: A change lands on main." } } },
  { call = { write_spec = { spec = "add", status = "draft", body = "- ADD-1: One Cargo workspace." } } },
  { call = { message = { to = "builder", body = "set up", attachments = [] } } },
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds the workspace.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Build it", ask = "One change.", attachments = [] } }, effort = "low" } }, save = "it" },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "The change is with Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Build it" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "Rust", charter = "Changes the workspace." } }, task = { new = { title = "Change and check", ask = "One change.", attachments = [] } }, effort = "low" } }, save = "it" },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "The change is delegated.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "The change is in." }
repeat = true
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  # A merge whose check passed before, on the same files, lands in the accept itself, and the
  # report goes up; one still checked refuses the report, and the wait lasts until it lands.
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Shipped.", coverage = [{ spec = "BRD: Request", requirement = "Build and land the workspace change", met = true, how = "The Rust worker ran the checks and Tech accepted its landing." }] } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "The change's merge is checked.", done = 80 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "It landed on main." }
repeat = true
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Shipped.", coverage = [{ spec = "BRD: Request", requirement = "Build and land the workspace change", met = true, how = "The Rust worker ran the checks and Tech accepted its landing." }] } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"#;

const RULE: &str = "Run the four checks before you call a change done.";

const LIB_BEFORE: &str = "pub fn add(a: u32, b: u32) -> u32 {\n    a + b\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn adds() {\n        assert_eq!(super::add(2, 2), 4);\n    }\n}\n";

const LIB_AFTER: &str = "pub fn add(a: u32, b: u32) -> u32 {\n    a + b\n}\n\npub fn double(a: u32) -> u32 {\n    add(a, a)\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn adds() {\n        assert_eq!(super::add(2, 2), 4);\n    }\n\n    #[test]\n    fn doubles() {\n        assert_eq!(super::double(21), 42);\n    }\n}\n";

/// Marks where in the worker's command output each part starts.
const HOST: &str = "sandbox host:";
const NET: &str = "network interfaces:";
const BESIDE: &str = "beside the shown bin:";

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=b", "-c", "user.email=b@x"])
        .args(args)
        .output()
        .expect("git runs");
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// A repository of the shape of x100's own: a Cargo workspace with its `AGENTS.md`, history on
/// `main`, a second branch, a remote named `origin` (a bare repository beside it), an ignored
/// build directory, an ignored private file, and uncommitted work.
fn standin(base: &Path) -> PathBuf {
    let origin = base.join("origin.git");
    let repo = base.join("standin");
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::write(
        repo.join("Cargo.toml"),
        "[workspace]\nmembers = [\".\"]\n\n[package]\nname = \"standin\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .unwrap();
    std::fs::write(repo.join("src/lib.rs"), LIB_BEFORE).unwrap();
    std::fs::write(
        repo.join("AGENTS.md"),
        format!("# Working here\n\n{RULE}\n"),
    )
    .unwrap();
    std::fs::write(repo.join(".gitignore"), "/target/\n/NOTES.local.md\n").unwrap();
    std::fs::write(repo.join("README.md"), "A stand-in.\n").unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "The workspace"]);
    std::fs::write(repo.join("README.md"), "A stand-in for x100.\n").unwrap();
    git(&repo, &["commit", "-q", "-am", "The readme"]);
    git(&repo, &["branch", "feature"]);
    git(
        base,
        &[
            "clone",
            "-q",
            "--bare",
            &repo.display().to_string(),
            "origin.git",
        ],
    );
    git(
        &repo,
        &["remote", "add", "origin", &origin.display().to_string()],
    );
    git(&repo, &["fetch", "-q", "origin"]);
    std::fs::create_dir_all(repo.join("target/debug")).unwrap();
    std::fs::write(repo.join("target/debug/the-builders-build"), "b").unwrap();
    std::fs::write(repo.join("NOTES.local.md"), "private notes\n").unwrap();
    std::fs::write(repo.join("README.md"), "A stand-in for x100, edited.\n").unwrap();
    std::fs::write(repo.join("scratch.txt"), "untracked\n").unwrap();
    repo
}

/// What a developer finds in a repository: compared before and after x100 worked in it.
#[derive(Debug, PartialEq, Eq)]
struct Found {
    branches: String,
    remotes: String,
    pushed: String,
    status: String,
}

fn found(repo: &Path) -> Found {
    let origin = git(repo, &["remote", "get-url", "origin"]);
    Found {
        branches: git(
            repo,
            &[
                "for-each-ref",
                "--format=%(refname) %(objectname)",
                "refs/heads/",
                "refs/remotes/",
            ],
        )
        .lines()
        .filter(|l| !l.starts_with("refs/heads/x100/") && !l.starts_with("refs/heads/main "))
        .collect::<Vec<_>>()
        .join("\n"),
        remotes: git(repo, &["remote", "-v"]),
        pushed: git(Path::new(&origin), &["for-each-ref"]),
        // Changed, untracked and ignored files, x100's own folder aside.
        status: git(
            repo,
            &[
                "status",
                "--porcelain",
                "--ignored",
                "--untracked-files=all",
            ],
        )
        .lines()
        .filter(|l| !l.contains(".x100/"))
        .collect::<Vec<_>>()
        .join("\n"),
    }
}

/// A home for the daemon, with credentials where cargo and git keep them: what the project's
/// setup must never show.
fn home_with_credentials(base: &Path) -> PathBuf {
    let home = base.join("home");
    std::fs::create_dir_all(home.join(".cargo/bin")).unwrap();
    std::fs::write(home.join(".cargo/bin/tool"), "").unwrap();
    std::fs::write(
        home.join(".cargo/credentials.toml"),
        "[registry]\ntoken = \"not-a-real-token\"\n",
    )
    .unwrap();
    std::fs::write(home.join(".git-credentials"), "https://u:not-real@x\n").unwrap();
    home
}

/// The builder's own Rust toolchain, shown read-only: never `~/.cargo` whole.
fn toolchain() -> (Vec<PathBuf>, Vec<(String, String)>) {
    let home = PathBuf::from(std::env::var("HOME").expect("a home"));
    let cargo_home = std::env::var("CARGO_HOME").map_or(home.join(".cargo"), PathBuf::from);
    let rustup_home = std::env::var("RUSTUP_HOME").map_or(home.join(".rustup"), PathBuf::from);
    let show = ["bin", "registry", "git"]
        .iter()
        .map(|d| cargo_home.join(d))
        .filter(|p| p.exists())
        .chain([rustup_home.clone()])
        .collect();
    let env = vec![
        ("CARGO_HOME".into(), cargo_home.display().to_string()),
        ("RUSTUP_HOME".into(), rustup_home.display().to_string()),
        ("CARGO_INCREMENTAL".into(), "0".into()),
        ("CARGO_TERM_COLOR".into(), "never".into()),
    ];
    (show, env)
}

/// What the worker runs: where it is, then the commands.
fn work(home: &Path, commands: &str) -> String {
    format!(
        "echo \"{HOST} $(hostname)\"; echo \"{NET} $(tail -n +3 /proc/net/dev | cut -d: -f1 | \
         tr -d ' ' | tr '\\n' ' ')\"; echo \"{BESIDE} $(ls -A {}/.cargo | tr '\\n' ' ')\"; \
         {commands}",
        home.display()
    )
}

/// The script, with the worker writing `change`'s file before it runs `work`.
fn script(work: &str, change: (&str, &str)) -> String {
    let toml = |s: &str| {
        s.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
    };
    let change = format!(
        "{{ write = \"{}\", content = \"{}\" }},",
        change.0,
        toml(change.1)
    );
    SCRIPT
        .replace("CHANGE", &change)
        .replace("\"WORK\"", &format!("\"{}\"", toml(work)))
}

struct Run {
    env: Env,
    daemon: DaemonProc,
    client: Client,
    project: ProjectId,
    repo: PathBuf,
    home: PathBuf,
}

/// A daemon whose home holds credentials, and the repository opened as a project with the
/// toolchain shown. `open_on_folder` false makes the project on a fresh folder instead, as a
/// project that is not opened on the repository would be.
async fn open(
    repo: impl FnOnce(&Path) -> PathBuf,
    open_on_folder: bool,
    data: Option<PathBuf>,
) -> Run {
    let mut env = Env::new();
    if let Some(data) = data {
        env.data = data;
    }
    let home = home_with_credentials(env.dir.path());
    let repo = repo(env.dir.path());
    let daemon = DaemonProc::spawn_adding(
        env.daemon_args(Path::new(env!("CARGO_BIN_EXE_x100d-fake-harness"))),
        &[("HOME", home.display().to_string())],
    );
    let client = env.client().await;
    let project = client
        .request(CreateProject {
            source: if open_on_folder {
                x100_proto::ProjectSource::Local {
                    path: repo.display().to_string(),
                }
            } else {
                x100_proto::ProjectSource::New {
                    name: "Dogfood".into(),
                }
            },
            settings: None,
        })
        .await
        .expect("the project is created")
        .project;
    client
        .wait_for(WAIT, |s| s.projects.get(&project)?.project().map(|_| ()))
        .await
        .expect("the client follows the new project");
    Run {
        env,
        daemon,
        client,
        project,
        repo,
        home,
    }
}

impl Run {
    async fn set(&self, change: SettingChange) -> Result<(), String> {
        self.client
            .change_setting(self.project, change)
            .await
            .map(drop)
            .map_err(|e| e.to_string())
    }

    async fn transcript(&self, agent: AgentId) -> Vec<Item> {
        self.client
            .request(ReadTranscript {
                project: self.project,
                agent,
                after: None,
                limit: 1000,
            })
            .await
            .unwrap()
            .entries
            .into_iter()
            .map(|e| e.entry.item)
            .collect()
    }

    /// What the worker's `run` printed.
    async fn printed(&self, agent: AgentId) -> String {
        self.transcript(agent)
            .await
            .into_iter()
            .filter_map(|i| match i {
                Item::ToolResult { output, .. } if output.contains(HOST) => Some(output),
                _ => None,
            })
            .collect()
    }

    fn checks(&self, title: &str) -> Vec<CheckRun> {
        let p = self.client.project(self.project).unwrap();
        let Some(task) = p.tasks().find(|t| t.task.title == title) else {
            return Vec::new();
        };
        p.thread(Target::Task(task.task.id))
            .map(|entries| {
                entries
                    .iter()
                    .filter_map(|e| match &e.said {
                        Said::Check(r) => Some(r.clone()),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Ships the builder's task: the worker changes, builds and tests the workspace, and the
    /// change merges up to main.
    async fn ship(&self, limit: Duration) {
        self.client
            .send_chat(self.project, "Ship it", vec![], None)
            .await
            .unwrap();
        let project = self.project;
        self.client
            .wait_for(limit, |s| {
                let p = s.projects.get(&project)?;
                let t = p.tasks().find(|t| t.task.title == "Ship it")?;
                matches!(t.state, TaskState::Done(..)).then_some(())
            })
            .await
            .unwrap_or_else(|_| {
                panic!(
                    "the builder's task is done\n{}",
                    dump(&self.client, self.project)
                )
            });
    }
}

fn opened_on(events: &[ProjectEvent]) -> Option<&x100_core::project::Opened> {
    events.iter().find_map(|e| match e {
        ProjectEvent::Opened(o) => Some(o),
        _ => None,
    })
}

/// Everything the check asks of x100 on a repository, shown on one run.
async fn builds_itself(
    run: &Run,
    (check, check_limit, check_says): (&str, Duration, &str),
    finds: &[&str],
    run_limit: Duration,
) {
    let before = found(&run.repo);
    let head = git(&run.repo, &["rev-parse", "HEAD"]);
    let log: Vec<ProjectEvent> = run
        .client
        .read_events_before(run.project, None, 5_000)
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.event)
        .collect();
    let opened = opened_on(&log).expect("the log says what the project was opened on");
    assert_eq!(opened.branch, "main");
    assert_eq!(opened.head.0, head);
    assert_eq!(opened.remotes, vec!["origin".to_owned()]);
    assert!(
        opened.added.iter().all(|a| *a == Added::Excluded),
        "x100 added at most the exclude line: {:?}",
        opened.added
    );

    // A path that would show cargo's credentials is refused; the toolchain's parts are not.
    let whole = SandboxSetup {
        show: vec![run.home.join(".cargo")],
        ..SandboxSetup::default()
    };
    let refused = run.set(SettingChange::Sandbox(whole)).await.unwrap_err();
    assert!(refused.contains("credentials"), "{refused}");
    let (mut show, env) = toolchain();
    show.push(run.home.join(".cargo/bin"));
    run.set(SettingChange::Sandbox(SandboxSetup {
        show,
        env: env.into_iter().collect(),
        build_room: None,
    }))
    .await
    .unwrap();
    run.set(SettingChange::MergeReview(Some(MergeReview::None)))
        .await
        .unwrap();
    run.set(SettingChange::Check(Some(CheckCommand {
        command: check.to_owned(),
        dir: "".into(),
        limit: check_limit,
        network: false,
        gates: CheckGates::Every,
    })))
    .await
    .unwrap();

    run.ship(run_limit).await;
    let p = run.client.project(run.project).unwrap();
    let worker = p.agents().find(|a| a.role == "Rust").unwrap();

    // The worker built and tested inside its sandbox, with loopback alone, and cargo printed it.
    let printed = run.printed(worker.id).await;
    assert!(printed.contains(&format!("{HOST} x100")), "{printed}");
    assert!(printed.contains(&format!("{NET} lo \n")), "{printed}");
    assert!(printed.contains(&format!("{BESIDE} bin \n")), "{printed}");
    for line in finds {
        assert!(
            printed.contains(line),
            "the worker's run printed {line:?}:\n{printed}"
        );
    }

    // Its start pack carried the repository's rules.
    let driver = *worker.drivers.first().expect("the worker had a driver");
    let pack = run
        .client
        .request(ReadStartPack {
            project: run.project,
            driver,
        })
        .await
        .unwrap()
        .text;
    let rules = run.repo.join("AGENTS.md");
    let first_rule = std::fs::read_to_string(rules)
        .unwrap()
        .lines()
        .find(|l| l.len() > 20)
        .unwrap()
        .to_owned();
    assert!(pack.contains("THE REPOSITORY'S RULES"), "{pack}");
    assert!(pack.contains(&first_rule), "{pack}");

    // Its change landed on main with the check's output in its task's thread. The builder's task,
    // whose work landed through it, has nothing more to land and nothing to check.
    assert!(
        run.checks("Ship it").is_empty(),
        "the builder's close lands nothing and runs no check"
    );
    {
        let title = "Change and check";
        let runs = run.checks(title);
        let passed = runs
            .iter()
            .find(|r| r.outcome == CheckOutcome::Passed)
            .unwrap_or_else(|| panic!("a passing check in {title}'s thread: {runs:#?}"));
        assert!(
            passed.output.contains(check_says),
            "{title}'s check printed {check_says:?}: {}",
            passed.output
        );
        if passed.reused.is_none() {
            let whole = run
                .client
                .request(ReadFile {
                    project: run.project,
                    file: passed.log.expect("the check's whole output is a file"),
                })
                .await
                .unwrap()
                .data
                .0;
            let whole = String::from_utf8_lossy(&whole);
            assert!(
                whole.contains(check_says),
                "{title}'s whole output holds {check_says:?}: {whole}"
            );
        }
    }
    let after = git(&run.repo, &["rev-parse", "HEAD"]);
    assert_ne!(after, head, "main moved");
    git(&run.repo, &["merge-base", "--is-ancestor", &head, &after]);

    // The worker's build output went once its work merged, with its worktree for the task once
    // no driver works in it; its branch for the task keeps the work.
    let p = run.client.project(run.project).unwrap();
    let branch = p
        .branches()
        .find(|b| b.worker == worker.id)
        .expect("the worker's branch for its task");
    let worktree = x100_store::Git::new(&run.repo).task_worktree_path(worker.id, branch.task);
    assert!(
        !worktree.join("target").exists(),
        "the worker's build is gone"
    );
    let files = git(&run.repo, &["ls-tree", "--name-only", &branch.name]);
    assert!(
        files.contains("Cargo.toml"),
        "the branch keeps the work: {files}"
    );

    // The repository is as a developer left it, but for main and x100's branches.
    assert_eq!(found(&run.repo), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repository_opens_as_a_project_and_a_worker_builds_tests_and_lands_a_change() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let mut run = open(standin, true, None).await;
    let work = work(&run.home, "cargo build 2>&1; cargo test 2>&1");
    std::fs::write(
        run.env.scripts.join("fake.toml"),
        script(&work, ("src/lib.rs", LIB_AFTER)),
    )
    .unwrap();
    let log = run
        .client
        .read_events_before(run.project, None, 100)
        .await
        .unwrap();
    let events: Vec<ProjectEvent> = log.into_iter().map(|e| e.event).collect();
    let opened = opened_on(&events).expect("opened");
    assert_eq!(opened.added, vec![Added::Excluded]);
    assert_eq!(opened.branches, 2);
    builds_itself(
        &run,
        (
            "cargo test 2>&1",
            Duration::from_secs(300),
            "test result: ok. 2 passed",
        ),
        &[
            "Compiling standin v0.1.0",
            "test tests::doubles ... ok",
            "test result: ok. 2 passed",
        ],
        WAIT * 6,
    )
    .await;
    let lib = std::fs::read_to_string(run.repo.join("src/lib.rs")).unwrap();
    assert_eq!(
        lib, LIB_AFTER,
        "the change is on main, in the builder's checkout"
    );
    run.daemon.terminate();
}

/// A path in the sandbox setup is judged by where it leads: a link to a credential, or to a
/// folder that holds one, is refused naming the credential, and so is the home's real path when
/// the daemon is told its home by a link, as a home under a linked `/home` is.
#[tokio::test(flavor = "multi_thread")]
async fn a_link_that_leads_to_credentials_is_refused_naming_them() {
    let env = Env::new();
    let home = home_with_credentials(env.dir.path());
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    std::fs::create_dir_all(home.join(".config/gh")).unwrap();
    let real = home.canonicalize().unwrap();
    let links = env.dir.path().join("links");
    std::fs::create_dir_all(&links).unwrap();
    std::os::unix::fs::symlink(&home, links.join("home")).unwrap();
    for (link, to) in [
        ("cargo", ".cargo"),
        ("ssh", ".ssh"),
        ("config", ".config"),
        ("bin", ".cargo/bin"),
    ] {
        std::os::unix::fs::symlink(home.join(to), links.join(link)).unwrap();
    }
    let mut daemon = DaemonProc::spawn_adding(
        env.daemon_args(Path::new(env!("CARGO_BIN_EXE_x100d-fake-harness"))),
        &[("HOME", links.join("home").display().to_string())],
    );
    let client = env.client().await;
    let project = client
        .request(CreateProject {
            source: x100_proto::ProjectSource::New {
                name: "Project".into(),
            },
            settings: None,
        })
        .await
        .expect("the project is created")
        .project;
    let set = |show: PathBuf| {
        client.change_setting(
            project,
            SettingChange::Sandbox(SandboxSetup {
                show: vec![show],
                ..SandboxSetup::default()
            }),
        )
    };
    for (shown, credential) in [
        (links.join("cargo"), ".cargo/credentials"),
        (links.join("ssh"), ".ssh"),
        (links.join("config"), ".config/git/credentials"),
        (home.join(".cargo"), ".cargo/credentials"),
    ] {
        let refused = set(shown.clone())
            .await
            .expect_err("a path to credentials is refused")
            .to_string();
        assert!(
            refused.contains(&format!(
                "{} leads to {}, where credentials are kept",
                shown.display(),
                real.join(credential).display()
            )),
            "{}: {refused}",
            shown.display()
        );
    }
    set(links.join("bin"))
        .await
        .expect("a link to a folder of tools is taken");
    daemon.terminate();
}

/// A checkout with no branch is refused, saying so, since the builder's tasks merge into the branch
/// checked out; the daemon adds no project and the repository is as it was, its exclude file too.
#[tokio::test(flavor = "multi_thread")]
async fn a_detached_checkout_is_refused_and_left_as_it_was() {
    let env = Env::new();
    let repo = standin(env.dir.path());
    git(&repo, &["checkout", "-q", "--detach"]);
    let exclude = repo.join(".git/info/exclude");
    let before = (
        found(&repo),
        git(&repo, &["rev-parse", "HEAD", "main"]),
        std::fs::read_to_string(&exclude).ok(),
    );
    let mut daemon = env.spawn();
    let client = env.client().await;
    let refused = client
        .request(CreateProject {
            source: x100_proto::ProjectSource::Local {
                path: repo.display().to_string(),
            },
            settings: None,
        })
        .await
        .expect_err("a detached checkout is refused")
        .to_string();
    assert!(
        refused.contains(&format!(
            "{} has no branch checked out, so x100 has nowhere to merge the builder's work: \
             check out a branch and try again",
            repo.canonicalize().unwrap().display()
        )),
        "{refused}"
    );
    let listed = client.request(ListProjects {}).await.unwrap().projects;
    assert!(listed.is_empty(), "no project is added: {listed:?}");
    let after = (
        found(&repo),
        git(&repo, &["rev-parse", "HEAD", "main"]),
        std::fs::read_to_string(&exclude).ok(),
    );
    assert_eq!(after, before, "the repository is as it was");
    daemon.terminate();
}

/// The tests of this workspace that fail inside a sandbox and pass on the host (`docs/STATUS.md`,
/// R12): those that need a browser, which here is a snap that cannot start in a user namespace
/// (the recorder's, the app's evidence test and the benchmark's runs and suite),
/// Docker's socket, which no sandbox may see, or the machine's own network, which a sandbox does
/// not have, so a sandbox inside one that asks for the network finds loopback alone.
/// `docs/DOGFOOD.md` gives the same list to the check.
const CANNOT_RUN_NESTED: &[&str] = &[
    "a_recorded_page_shows_in_files_as_evidence_of_its_task",
    "a_page_in_a_working_directory_is_served_for_the_recording_alone",
    "a_page_the_test_serves_is_recorded_playing_its_steps_and_reaches_nothing_else",
    "a_step_that_cannot_be_played_says_which_and_why",
    "container::",
    "bubblewrap::contained",
    "bubblewrap::a_served_port_is_reachable_on_the_hosts_loopback_only",
    "a_server_an_agent_exposes_answers_on_the_builders_loopback_until_its_process_ends",
    "at_every_decision_nothing_listens_until_the_builder_approves",
    "an_eval_given_the_network_reaches_it_and_is_otherwise_contained_as_before",
    "bubblewrap::the_network_is_there_only_when_asked_for",
    // The benchmark's runs and its suite, which play the task in a browser.
    "the_three_arms_run_to_their_budget_and_the_report_draws_each_curve",
    "a_question_is_answered_by_the_script_and_without_an_answer_the_run_is_blocked",
    "a_run_in_which_nothing_happens_with_money_left_ends_idle",
    "a_run_past_its_wall_clock_limit_ends_there",
    "a_run_whose_daemon_was_killed_under_it_fails_and_starts_again",
    "a_run_whose_runner_and_daemon_were_killed_starts_again",
    "a_run_whose_runner_was_killed_is_told_from_a_finished_one_and_starts_again",
    "the_solo_agent_holds_no_key_and_reaches_nothing_off_the_allow_list",
    "a_pilot_refuses_the_public_suite_and_plays_a_private_one",
    "an_agent_of_an_x100_arm_finds_nothing_of_the_suite",
    "the_solo_agent_finds_nothing_of_the_suite",
    "a_step_waits_for_the_page_to_finish_the_last_before_it_acts",
    "evals_at_once_share_nothing_and_each_scores_exactly",
    "the_suite_scores_the_starting_state_and_each_reference_part_exactly",
];

/// The same on a clone of this repository: `X100_DOGFOOD_CLONE` names the clone, whose `origin`
/// must be a local path. The worker builds the workspace and runs its tests; the check before
/// every merge is the four checks, as `docs/DOGFOOD.md` gives them.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "by hand: a full build and test of x100 inside a sandbox, twice, an hour or more and tens of gigabytes"]
async fn x100s_own_repository_by_hand() {
    let clone = PathBuf::from(std::env::var("X100_DOGFOOD_CLONE").expect("X100_DOGFOOD_CLONE"));
    // The check's sandbox has its home under the daemon's data directory, and the daemon tests it
    // runs put sockets under that home: a data directory at a short path keeps them under the
    // 107 bytes a socket's path may have, as the owner's `~/.local/share/x100` does.
    let data = PathBuf::from(std::env::var("X100_DOGFOOD_DATA").expect("X100_DOGFOOD_DATA"));
    let mut run = open(|_| clone.clone(), true, Some(data)).await;
    // A full test run is one long command, and a tool that runs is given six stall timeouts.
    run.client
        .request(x100_proto::SetDaemonSetting {
            setting: x100_core::settings::DaemonSetting::StallTimeout(Duration::from_secs(3600)),
        })
        .await
        .unwrap();
    let skips: String = CANNOT_RUN_NESTED
        .iter()
        .map(|t| format!(" --skip {t}"))
        .collect();
    let tests = format!(
        "CARGO_BUILD_JOBS=8 cargo test --workspace --no-fail-fast -- --test-threads=8{skips}"
    );
    // The scratch clone's path is too long for the daemon tests' sockets under its worktree, so
    // the worker's tests build in its sandbox's `/tmp`, which they do not expect: three of them
    // then fail for that alone. The check builds in its sandbox's home, as the owner's would.
    let work = work(
        &run.home,
        &format!(
            "s=$(date +%s); CARGO_BUILD_JOBS=8 cargo build --workspace 2>&1 | tail -3; echo \
             \"build took $(( $(date +%s) - s )) s\"; du -sh target; s=$(date +%s); \
             CARGO_TARGET_DIR=/tmp/t {tests} > /tmp/test.log 2>&1; echo \"test exit $?\"; \
             grep '^test result:' /tmp/test.log | awk '{{p+=$4; f+=$6; i+=$8}} END {{print \
             \"passed\", p, \"failed\", f, \"ignored\", i}}'; grep -A40 '^failures:$' \
             /tmp/test.log | grep '^    ' | sort -u; echo \"test took $(( $(date +%s) - s )) \
             s\"; du -sh /tmp/t; rm -rf /tmp/t"
        ),
    );
    std::fs::write(
        run.env.scripts.join("fake.toml"),
        script(
            &work,
            ("docs/dogfood-run.md", "A change by x100's own worker.\n"),
        ),
    )
    .unwrap();
    let check = format!(
        "export CARGO_TARGET_DIR=\"$HOME/target\"; s=$(date +%s); CARGO_BUILD_JOBS=8 cargo build \
         --workspace && CARGO_BUILD_JOBS=8 cargo clippy --workspace --all-targets -- -D warnings \
         && cargo fmt --check && {tests} > \"$HOME/test.log\" 2>&1; e=$?; cat \"$HOME/test.log\"; grep -E \
         '^(test result: FAILED|failures:|    [a-z_:]+$|error)' \"$HOME/test.log\"; grep \
         '^test result:' \"$HOME/test.log\" | awk '{{p+=$4; f+=$6; i+=$8}} END {{print \
         \"tests: passed\", p, \"failed\", f, \"ignored\", i}}'; du -sh \"$HOME/target\"; \
         echo \"check took $(( $(date +%s) - s )) s\"; [ $e -eq 0 ] && echo 'the checks passed'"
    );
    builds_itself(
        &run,
        (&check, Duration::from_secs(3 * 3600), "the checks passed"),
        &["Finished `dev` profile", "test exit"],
        Duration::from_secs(6 * 3600),
    )
    .await;
    run.daemon.terminate();
}
