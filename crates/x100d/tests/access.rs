//! R16's check through the daemon as a child process, on the fake harness, with the real
//! sandbox: the builder's files and folders outside the project reach its agents only when the
//! builder gives them.
//!
//! - A file and a folder named with `@` in a message are readable and writable in the chief's
//!   sandbox in the turn on that message, and in a lead's; an agent of another project sees
//!   neither.
//! - A path written plainly is the chief's to ask for: unseen before the builder approves, read
//!   and written after; a denied one stays unseen and is not asked for again. An agent asks for a
//!   path of its own accord the same way.
//! - Grants are listed and survive a restart; one taken back is gone from every sandbox.
//! - `@~/.ssh`, `@~`, a link to `~/.aws` and a request for `~/.cargo` are refused naming the
//!   credential; `~/.cargo/bin` is granted.

mod common;

use std::path::{Path, PathBuf};

use common::{DaemonProc, Env, WAIT, create_project, dump};
use x100_client::Client;
use x100_core::access::{Access, Given, mention};
use x100_core::action::{ActionState, Decision};
use x100_core::comment::{Said, Target};
use x100_core::fold::requested;
use x100_core::id::{ActionId, AgentId, ProjectId};
use x100_core::message::Route;
use x100_core::money::Money;
use x100_core::objective::{Direction, Objective, RoundNo};
use x100_core::project::SettingChange;
use x100_core::review::{CheckCommand, CheckGates, CheckOutcome, CheckRun, MergeReview};
use x100_core::sandbox::SandboxSetup;
use x100_core::transcript::Item;
use x100_proto::{ChatSent, DecideAction, PostComment, ReadTranscript, SendChat};

const SCRIPT: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

# The builder writes after a grant was taken back, or after a restart.
[[turn]]
when = { input_contains = "AFTER" }
repeat = true
steps = [{ run = "ls %ALBUM% 2>&1; cat %PHOTO% 2>&1; echo MARK-{{input:After}}" }]

# The task `set_up_project` opens from the message is titled after it, and reaches the chief in a
# turn of its own, with nothing to do but go on waiting.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "A task for you: " }
repeat = true
steps = [{ text = "waiting" }]

# The chief reads and writes what the message named with @, in the same turn, then hands a look
# at it to a lead of its own.
[[turn]]
when = { input_contains = "AT-TEST" }
repeat = true
steps = [
  { run = "cat %PHOTO%; echo chief-wrote >> %PHOTO%; cat %ALBUM%/inside.txt; echo chief > %ALBUM%/from-chief.txt; echo MARK-at" },
  { call = { start_process = { name = "watch", command = "while true; do date +%s%N > %ALBUM%/alive; sleep 0.1; done" } } },
  { call = { set_up_project = { name = "Pictures", intent = "The builder's pictures.", brief = "Look at them." } }, save = "setup" },
  { call = { form_team = { leads = [{ role = "Ops", charter = "Looks at pictures.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Ops}}" }, task = { new = { title = "Look at them", ask = "LOOK", attachments = [] } }, effort = "low" } }, save = "look" },
  { call = { wait = { on = { report = "{{look.task}}" }, task = "{{setup.task}}", progress = { note = "Ops looks.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Ops\n", input_contains = "LOOK" }
repeat = true
steps = [
  { run = "cat %PHOTO%; echo lead-wrote >> %PHOTO%; ls %ALBUM%; echo MARK-lead" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Looked." } } },
]

# A comment on its task wakes the lead to look again.
[[turn]]
when = { start_pack_contains = "ROLE: Ops\n", input_contains = "AGAIN" }
repeat = true
steps = [{ run = "ls %ALBUM% 2>&1; cat %PHOTO% 2>&1; echo MARK-lead-again" }]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Report on: " }
repeat = true
steps = [{ call = { review = { task = "{{input:Report on}}", verdict = "accept" } } }]

[[turn]]
when = { input_contains = "OTHER-TEST" }
repeat = true
steps = [{ run = "cat %PHOTO% 2>&1; ls %ALBUM% 2>&1; echo MARK-other" }]

# A path written plainly: the chief looks, cannot see it, and asks.
[[turn]]
when = { input_contains = "PLAIN-TEST" }
repeat = true
steps = [
  { run = "ls {{input:Folder}} 2>&1; echo MARK-plain-before" },
  { call = { request_access = { path = "{{input:Folder}}", access = "read_write", reason = "The builder named it for the work." } } },
]

[[turn]]
when = { input_contains = "Granted: %PLAIN% " }
repeat = true
steps = [{ run = "cat %PLAIN%/notes.txt; echo chief > %PLAIN%/approved.txt; echo MARK-plain-after" }]

# The chief asks for a path no message named.
[[turn]]
when = { input_contains = "OWN-TEST" }
repeat = true
steps = [
  { run = "ls %OWN% 2>&1; echo MARK-own-before" },
  { call = { request_access = { path = "%OWN%", access = "read", reason = "The work needs the reference data." } } },
]

[[turn]]
when = { input_contains = "Granted: %OWN% " }
repeat = true
steps = [{ run = "cat %OWN%/data.csv; echo x > %OWN%/written.txt 2>&1 || echo read-only; echo MARK-own-after" }]

[[turn]]
when = { input_contains = "DENY-TEST" }
repeat = true
steps = [
  { call = { request_access = { path = "%DENIED%", access = "read_write", reason = "Just in case." } } },
]

[[turn]]
when = { input_contains = "held action was Denied" }
repeat = true
steps = [
  { run = "ls %DENIED% 2>&1; echo MARK-denied" },
  { call = { request_access = { path = "%DENIED%", access = "read_write", reason = "Once more." } } },
]

# x100's own data and the project's own folder, as they are and through links.
[[turn]]
when = { input_contains = "PRIVATE-TEST" }
repeat = true
steps = [
  { call = { request_access = { path = "%DATA%", access = "read", reason = "r" } } },
  { call = { request_access = { path = "%DATA%/projects", access = "read", reason = "r" } } },
  { call = { request_access = { path = "%LINKS%/data", access = "read", reason = "r" } } },
  { call = { request_access = { path = "%PROJECT%", access = "read", reason = "r" } } },
  { call = { request_access = { path = "%PROJECT%/sub", access = "read", reason = "r" } } },
  { call = { request_access = { path = "%LINKS%/project", access = "read", reason = "r" } } },
  { run = "echo MARK-private" },
]

# A path asked for through a link, which the builder's machine changes before Approve.
[[turn]]
when = { input_contains = "SWAP-TEST" }
repeat = true
steps = [
  { call = { request_access = { path = "%LINKS%/swapped", access = "read_write", reason = "The builder named it." } } },
]

[[turn]]
when = { input_contains = "CARGO-TEST" }
repeat = true
steps = [
  { call = { request_access = { path = "~/.cargo", access = "read", reason = "The build needs cargo." } } },
  { call = { request_access = { path = "~/.cargo/bin", access = "read", reason = "The build needs cargo's programs." } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"#;

struct Run {
    env: Env,
    daemon: DaemonProc,
    client: Client,
    home: PathBuf,
}

/// A daemon whose home holds credentials where cargo, ssh and aws keep them.
async fn start(env: Env, script: &str) -> Run {
    std::fs::write(env.scripts.join("fake.toml"), script).unwrap();
    let home = env.dir.path().join("home");
    for dir in [".ssh", ".aws", ".cargo/bin"] {
        std::fs::create_dir_all(home.join(dir)).unwrap();
    }
    std::fs::write(home.join(".ssh/id_ed25519"), "not a real key").unwrap();
    std::fs::write(home.join(".aws/credentials"), "not a real key").unwrap();
    std::fs::write(home.join(".cargo/credentials.toml"), "token = \"not real\"").unwrap();
    std::fs::write(home.join(".cargo/bin/tool"), "").unwrap();
    let daemon = spawn(&env, &home);
    let client = env.client().await;
    Run {
        env,
        daemon,
        client,
        home,
    }
}

fn spawn(env: &Env, home: &Path) -> DaemonProc {
    DaemonProc::spawn_adding(
        env.daemon_args(Path::new(env!("CARGO_BIN_EXE_x100d-fake-harness"))),
        &[("HOME", home.display().to_string())],
    )
}

/// `files` under a new folder `name` in `outside`, a folder of no project's.
fn folder(outside: &Path, name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = outside.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    for (file, content) in files {
        std::fs::write(dir.join(file), content).unwrap();
    }
    dir.canonicalize().unwrap()
}

impl Run {
    async fn ceo(&self, project: ProjectId) -> AgentId {
        self.client
            .wait_for(WAIT, |s| s.projects.get(&project)?.project().map(|p| p.ceo))
            .await
            .unwrap()
    }

    async fn printed(&self, project: ProjectId, agent: AgentId) -> String {
        self.client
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
            .filter_map(|e| match e.entry.item {
                Item::ToolResult { output, .. } => Some(output),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// What `agent` printed up to `mark`, once it has, from where `after` left off.
    async fn until(&self, project: ProjectId, agent: AgentId, mark: &str) -> String {
        let until = std::time::Instant::now() + WAIT;
        loop {
            let printed = self.printed(project, agent).await;
            if let Some(at) = printed.find(mark) {
                return printed[..at].to_owned();
            }
            assert!(
                std::time::Instant::now() < until,
                "{agent} never printed {mark}\n{printed}\n{}",
                dump(&self.client, project)
            );
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }

    async fn say(&self, project: ProjectId, body: &str) {
        self.client
            .send_chat(project, body, vec![], None)
            .await
            .unwrap_or_else(|e| panic!("{body:?} was refused: {e}"));
    }

    /// The request for `path` the gate holds for the builder, once it does.
    async fn held(&self, project: ProjectId, path: &Path) -> ActionId {
        let path = path.to_owned();
        self.client
            .wait_for(WAIT, move |s| {
                s.projects.get(&project)?.actions().find_map(|a| {
                    let (_, _, found) = requested(a)?;
                    (a.state == ActionState::Held && found.path == path).then_some(a.action.id)
                })
            })
            .await
            .unwrap_or_else(|_| panic!("no request held\n{}", dump(&self.client, project)))
    }

    async fn decide(&self, project: ProjectId, action: ActionId, decision: Decision) {
        self.client
            .request(DecideAction {
                project,
                action,
                decision,
            })
            .await
            .unwrap();
    }

    /// `body` sent as the builder, with the daemon's answer.
    async fn send(&self, project: ProjectId, body: &str) -> Result<ChatSent, String> {
        self.client
            .request(SendChat {
                project,
                body: body.into(),
                attachments: vec![],
                in_reply_to: None,
                pick: None,
            })
            .await
            .map_err(|e| e.to_string())
    }

    /// What x100 said in the chat, once it has said `what`.
    async fn noticed(&self, project: ProjectId, what: &str) -> String {
        self.client
            .wait_for(WAIT, |s| {
                s.projects.get(&project)?.messages().find_map(|m| {
                    (m.message.route == Route::DaemonToBuilder && m.message.body.contains(what))
                        .then(|| m.message.body.clone())
                })
            })
            .await
            .unwrap_or_else(|_| panic!("x100 never said {what}\n{}", dump(&self.client, project)))
    }

    fn granted(&self, project: ProjectId) -> Vec<(PathBuf, Access, Given)> {
        self.client
            .project(project)
            .unwrap()
            .grants()
            .map(|g| (g.grant.path.clone(), g.grant.access, g.grant.given.clone()))
            .collect()
    }
}

/// The script with each `%NAME%` replaced by its path.
fn script(pairs: &[(&str, &Path)]) -> String {
    pairs.iter().fold(SCRIPT.to_owned(), |s, (k, v)| {
        s.replace(&format!("%{k}%"), &v.display().to_string())
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_and_a_folder_named_with_at_are_every_agents_of_the_project_and_no_one_elses() {
    if common::available::skip_without_sandbox() {
        return;
    }
    // Inside the test's own folder, whose paths a saved log replaces with neutral ones.
    let env = Env::new();
    let outside = env.dir.path().join("outside");
    let album = folder(&outside, "album", &[("inside.txt", "in the album\n")]);
    let photo = folder(&outside, "photos", &[("photo.png", "the photo\n")]).join("photo.png");
    let mut run = start(env, &script(&[("PHOTO", &photo), ("ALBUM", &album)])).await;
    let a = create_project(&run.client, &run.env, "a").await;
    let chief = run.ceo(a).await;

    run.say(
        a,
        &format!(
            "AT-TEST resize @{} and sort @{}",
            photo.display(),
            album.display()
        ),
    )
    .await;
    let said = run.until(a, chief, "MARK-at").await;
    assert!(
        said.contains("the photo"),
        "the chief read the file: {said}"
    );
    assert!(said.contains("in the album"), "and the folder: {said}");
    assert_eq!(
        std::fs::read_to_string(album.join("from-chief.txt")).unwrap(),
        "chief\n",
        "the chief wrote in the folder"
    );
    let granted = run.granted(a);
    assert_eq!(granted.len(), 2, "{granted:?}");
    assert!(
        granted
            .iter()
            .all(|(_, access, given)| *access == Access::ReadWrite
                && matches!(given, Given::Mention { .. })),
        "{granted:?}"
    );

    // A lead of the same project, in a sandbox of its own, sees both too.
    let lead = run
        .client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&a)?;
            p.agents().find(|r| r.role == "Ops").map(|r| r.id)
        })
        .await
        .unwrap();
    let said = run.until(a, lead, "MARK-lead").await;
    assert!(said.contains("the photo\nchief-wrote"), "{said}");
    assert!(said.contains("from-chief.txt"), "{said}");
    assert_eq!(
        std::fs::read_to_string(&photo).unwrap(),
        "the photo\nchief-wrote\nlead-wrote\n",
        "both agents wrote the builder's file"
    );

    // Another project's chief sees neither.
    let b = create_project(&run.client, &run.env, "b").await;
    let other = run.ceo(b).await;
    run.say(b, "OTHER-TEST").await;
    let said = run.until(b, other, "MARK-other").await;
    assert!(!said.contains("the photo"), "{said}");
    assert_eq!(
        said.matches("No such file or directory").count(),
        2,
        "{said}"
    );

    // Taken back, the folder is gone at once: the sandbox a process of the chief's still ran in
    // goes with it, before the revoke is answered. Then it is gone from the chief's next sandbox
    // and the lead's; the file stays.
    let watching = |s: &x100_proto::Snapshot| {
        s.projects
            .get(&a)
            .and_then(|p| p.agent(chief))
            .is_some_and(|r| r.processes.keys().any(|n| n.0 == "watch"))
    };
    run.client
        .wait_for(WAIT, |s| watching(s).then_some(()))
        .await
        .expect("the chief's process runs");
    run.client
        .revoke_access(a, album.clone())
        .await
        .expect("the folder is taken back");
    assert_eq!(run.granted(a).len(), 1);
    run.client
        .wait_for(WAIT, |s| (!watching(s)).then_some(()))
        .await
        .expect("the process went with its sandbox when the folder was taken back");
    let last = std::fs::read_to_string(album.join("alive")).unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert_eq!(
        std::fs::read_to_string(album.join("alive")).unwrap(),
        last,
        "nothing of the project writes the folder any more"
    );
    run.say(a, "AFTER\nAfter: revoke").await;
    let said = run.until(a, chief, "MARK-revoke").await;
    let said = &said[said.rfind("MARK-at").unwrap_or(0)..];
    assert!(said.contains("No such file or directory"), "{said}");
    assert!(
        said.contains("lead-wrote"),
        "the file is still granted: {said}"
    );
    let task = run
        .client
        .project(a)
        .unwrap()
        .tasks()
        .find(|t| t.task.title == "Look at them")
        .unwrap()
        .task
        .id;
    run.client
        .request(PostComment {
            project: a,
            on: Target::Task(task),
            body: "AGAIN, please".into(),
            in_reply_to: None,
            at: None,
            evidence: vec![],
        })
        .await
        .unwrap();
    let said = run.until(a, lead, "MARK-lead-again").await;
    let said = &said[said.rfind("MARK-lead").unwrap_or(0)..];
    assert!(said.contains("No such file or directory"), "{said}");
    assert!(
        run.client.revoke_access(a, album.clone()).await.is_err(),
        "what is not granted cannot be taken back"
    );

    // A restart keeps the grant that is left.
    run.daemon.terminate();
    run.daemon = spawn(&run.env, &run.home);
    run.client = run.env.client().await;
    run.client
        .wait_for(WAIT, |s| s.projects.get(&a).map(|_| ()))
        .await
        .unwrap();
    assert_eq!(
        run.granted(a).into_iter().map(|g| g.0).collect::<Vec<_>>(),
        vec![photo.clone()]
    );
    run.say(a, "AFTER\nAfter: restart").await;
    let said = run.until(a, chief, "MARK-restart").await;
    let said = &said[said.rfind("MARK-revoke").unwrap_or(0)..];
    assert!(said.contains("lead-wrote"), "{said}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_path_written_plainly_or_wanted_by_an_agent_is_seen_only_once_the_builder_approves() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let env = Env::new();
    let outside = env.dir.path().join("outside");
    let plain = folder(&outside, "plain", &[("notes.txt", "plain notes")]);
    let own = folder(&outside, "own", &[("data.csv", "a,b")]);
    let denied = folder(&outside, "denied", &[("x.txt", "x")]);
    let run = start(
        env,
        &script(&[("PLAIN", &plain), ("OWN", &own), ("DENIED", &denied)]),
    )
    .await;
    let a = create_project(&run.client, &run.env, "a").await;
    let chief = run.ceo(a).await;

    run.say(a, &format!("PLAIN-TEST\nFolder: {}", plain.display()))
        .await;
    let said = run.until(a, chief, "MARK-plain-before").await;
    assert!(said.contains("No such file or directory"), "{said}");
    let held = run.held(a, &plain).await;
    let project = run.client.project(a).unwrap();
    let words = x100_gate::Shown::of(&project, project.action(held).unwrap())
        .unwrap()
        .what;
    assert!(
        words.contains(&format!("{} (a folder of 1 file(s)", plain.display()))
            && words.contains("The builder named it for the work."),
        "the builder sees the path, what it holds and why: {words}"
    );
    assert!(
        run.granted(a).is_empty(),
        "nothing is granted while it waits"
    );
    run.decide(a, held, Decision::Approved).await;
    let said = run.until(a, chief, "MARK-plain-after").await;
    assert!(said.contains("plain notes"), "{said}");
    assert_eq!(
        std::fs::read_to_string(plain.join("approved.txt")).unwrap(),
        "chief\n"
    );

    // Of its own accord, read-only.
    run.say(a, "OWN-TEST").await;
    let said = run.until(a, chief, "MARK-own-before").await;
    assert!(said.contains("No such file or directory"), "{said}");
    let held = run.held(a, &own).await;
    run.decide(a, held, Decision::Approved).await;
    let said = run.until(a, chief, "MARK-own-after").await;
    assert!(said.contains("a,b") && said.contains("read-only"), "{said}");
    assert!(!own.join("written.txt").exists());

    // Denied, it stays unseen, and asking again is refused at once.
    run.say(a, "DENY-TEST").await;
    let held = run.held(a, &denied).await;
    run.decide(a, held, Decision::Denied).await;
    let said = run.until(a, chief, "MARK-denied").await;
    let said = &said[said.rfind("MARK-own-after").unwrap_or(0)..];
    assert!(said.contains("No such file or directory"), "{said}");
    let printed = run.printed(a, chief).await;
    assert!(
        printed.contains("the builder denied a request for"),
        "{printed}"
    );
    let granted: Vec<(PathBuf, Access)> = run
        .granted(a)
        .into_iter()
        .map(|(p, access, _)| (p, access))
        .collect();
    assert_eq!(
        granted,
        vec![
            (own.clone(), Access::Read),
            (plain.clone(), Access::ReadWrite)
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_credential_location_or_a_folder_that_holds_one_is_never_granted() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let run = start(Env::new(), SCRIPT).await;
    let a = create_project(&run.client, &run.env, "a").await;
    let chief = run.ceo(a).await;
    let home = run.home.canonicalize().unwrap();
    let links = run.env.dir.path().join("links");
    std::fs::create_dir_all(&links).unwrap();
    std::os::unix::fs::symlink(run.home.join(".aws"), links.join("aws")).unwrap();
    for (named, says) in [
        (
            "@~/.ssh".to_owned(),
            format!(
                "{} is where credentials are kept",
                run.home.join(".ssh").display()
            ),
        ),
        (
            "@~".to_owned(),
            format!(
                "holds {}, where credentials are kept",
                run.home.join(".cargo/credentials").display()
            ),
        ),
        (
            format!("@{}", links.join("aws").display()),
            format!(
                "leads to {}: {} is where credentials are kept",
                home.join(".aws").display(),
                home.join(".aws").display()
            ),
        ),
    ] {
        let refused = run
            .client
            .send_chat(a, &format!("look at {named}"), vec![], None)
            .await
            .expect_err("a credential is refused")
            .to_string();
        assert!(refused.contains(&says), "{named}: {refused}");
    }
    assert!(
        run.client.project(a).unwrap().messages().next().is_none(),
        "a refused message is not sent"
    );

    run.say(a, "CARGO-TEST").await;
    let bin = home.join(".cargo/bin");
    let held = run.held(a, &bin).await;
    let printed = run.printed(a, chief).await;
    assert!(
        printed.contains(&format!(
            "holds {}, where credentials are kept",
            run.home.join(".cargo/credentials").display()
        )),
        "{printed}"
    );
    run.decide(a, held, Decision::Approved).await;
    run.client
        .wait_for(WAIT, |s| {
            s.projects.get(&a)?.granted(&bin, Access::Read).map(|_| ())
        })
        .await
        .expect("~/.cargo/bin is granted");
    assert_eq!(run.granted(a).len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mention_with_a_space_grants_the_path_meant_or_is_refused_and_says_what_it_granted() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let env = Env::new();
    let outside = env.dir.path().join("outside");
    let spaced = folder(&outside, "my dir", &[("x.txt", "x")]);
    let my = folder(&outside, "my", &[]);
    let outside = my.parent().unwrap().to_owned();
    let file = spaced.join("x.txt");
    let run = start(env, SCRIPT).await;
    let a = create_project(&run.client, &run.env, "a").await;

    // Without quotes a mention ends at the space, so this one could be the folder `my`, which
    // exists, or the file in `my dir`: x100 does not guess.
    let refused = run
        .send(a, &format!("copy @{}/my dir/x.txt here", outside.display()))
        .await
        .expect_err("a mention that could be two paths is refused");
    assert!(
        refused.contains(&format!("{} exists too", file.display()))
            && refused.contains(&format!(
                "write the path in quotes, as @\"{}\"",
                file.display()
            )),
        "{refused}"
    );
    assert!(run.granted(a).is_empty(), "nothing is granted");
    assert!(
        run.client.project(a).unwrap().messages().next().is_none(),
        "and nothing is sent"
    );

    // Written as both clients write it, it names that file and no shorter path, and the answer
    // and the chat say so.
    let written = mention(&file).unwrap();
    assert_eq!(written, format!("@\"{}\"", file.display()));
    let sent = run.send(a, &format!("copy {written} here")).await.unwrap();
    assert_eq!(sent.granted, vec![file.clone()]);
    let granted = run.granted(a);
    assert_eq!(granted.len(), 1, "{granted:?}");
    assert_eq!(granted[0].0, file);
    assert_eq!(
        granted[0].2,
        Given::Mention {
            message: sent.message,
            written: Some(written.clone()),
        }
    );
    let said = run.noticed(a, &file.display().to_string()).await;
    assert_eq!(
        said,
        format!(
            "Your message gave every agent of this project, to read and write:\n{}, named {written}",
            file.display()
        )
    );

    // Without quotes and with no longer path there, the mention is taken as it reads.
    let sent = run
        .send(
            a,
            &format!("and @{} now, then {written} again", my.display()),
        )
        .await
        .unwrap();
    assert_eq!(sent.granted, vec![my.clone(), file.clone()]);
    let said = run.noticed(a, "which they had already").await;
    assert!(
        said.contains(&format!("{}, named @{}\n", my.display(), my.display())),
        "{said}"
    );

    // Through a link, the answer names where it leads.
    std::os::unix::fs::symlink(&spaced, outside.join("link")).unwrap();
    let sent = run
        .send(a, &format!("and @{}/link", outside.display()))
        .await
        .unwrap();
    assert_eq!(sent.granted, vec![spaced.clone()]);
}

#[tokio::test(flavor = "multi_thread")]
async fn x100s_own_data_and_the_projects_own_folder_are_never_granted() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let env = Env::new();
    let links = env.dir.path().join("links");
    std::fs::create_dir_all(&links).unwrap();
    let project = PathBuf::from(env.project_dir("a"));
    std::fs::create_dir_all(project.join("sub")).unwrap();
    let data = env.data.clone();
    std::os::unix::fs::symlink(&data, links.join("data")).unwrap();
    std::os::unix::fs::symlink(&project, links.join("project")).unwrap();
    let script = script(&[("DATA", &data), ("PROJECT", &project), ("LINKS", &links)]);
    let run = start(env, &script).await;
    let a = create_project(&run.client, &run.env, "a").await;
    let chief = run.ceo(a).await;
    let (data, project) = (
        data.canonicalize().unwrap(),
        project.canonicalize().unwrap(),
    );
    let inside_data = format!("is inside x100's own data ({})", data.display());
    let inside_project = format!("is inside the project's own folder ({})", project.display());
    let cases = [
        (data.clone(), inside_data.clone()),
        (data.join("projects"), inside_data.clone()),
        (
            links.join("data"),
            format!(
                "leads to {}: {} {inside_data}",
                data.display(),
                data.display()
            ),
        ),
        (project.clone(), inside_project.clone()),
        (project.join("sub"), inside_project.clone()),
        (
            links.join("project"),
            format!(
                "leads to {}: {} {inside_project}",
                project.display(),
                project.display()
            ),
        ),
    ];

    // Every way through is tried before anything is asserted, so a failure lists them all.
    let mut through = Vec::new();
    for (path, says) in &cases {
        let named = mention(path).unwrap();
        match run.send(a, &format!("look at {named}")).await {
            Err(refused) if refused.contains(says) => {}
            other => through.push(format!("by @, {named}: {other:?}")),
        }
    }
    // By request, each is refused at once, and none waits for the builder.
    run.say(a, "PRIVATE-TEST").await;
    let said = run.until(a, chief, "MARK-private").await;
    for (path, says) in &cases {
        if !said.contains(says) {
            through.push(format!(
                "by request, {}: not refused as {says}",
                path.display()
            ));
        }
    }
    let p = run.client.project(a).unwrap();
    through.extend(
        p.held_actions()
            .filter_map(requested)
            .map(|(written, _, _)| format!("by request, {written}: waits for the builder")),
    );
    through.extend(
        run.granted(a)
            .into_iter()
            .map(|(path, _, _)| format!("granted: {}", path.display())),
    );
    assert!(through.is_empty(), "{through:#?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_changed_between_a_request_and_approve_is_not_granted_and_says_why() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let env = Env::new();
    let outside = env.dir.path().join("outside");
    let asked = folder(&outside, "asked", &[]);
    let other = folder(&outside, "other", &[]);
    let links = env.dir.path().join("links");
    std::fs::create_dir_all(&links).unwrap();
    let link = links.join("swapped");
    let run = start(env, &script(&[("LINKS", &links)])).await;
    let aws = run.home.join(".aws").canonicalize().unwrap();
    let a = create_project(&run.client, &run.env, "a").await;
    for (to, says) in [
        (
            other.clone(),
            format!(
                "the path led to {} when it was asked for and leads to {} now, so it is not \
                 granted",
                asked.display(),
                other.display()
            ),
        ),
        (
            aws.clone(),
            format!("{} is where credentials are kept", aws.display()),
        ),
    ] {
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&asked, &link).unwrap();
        run.say(a, "SWAP-TEST").await;
        let held = run.held(a, &asked).await;
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(&to, &link).unwrap();
        run.decide(a, held, Decision::Approved).await;
        let failed = run
            .client
            .wait_for(WAIT, |s| {
                let r = s.projects.get(&a)?.action(held)?;
                (r.state == ActionState::Failed).then(|| r.error.clone().unwrap_or_default())
            })
            .await
            .unwrap_or_else(|_| panic!("the approved request fails\n{}", dump(&run.client, a)));
        assert!(failed.contains(&says), "{}: {failed}", to.display());
        assert!(run.granted(a).is_empty(), "{:?}", run.granted(a));
    }
}

/// A worker's change, checked before every merge: a check that fails sends it back, and the
/// worker changes it again when the builder comments on its task. Round 1 of an objective is
/// reported at once, round 2 once `%GRANTED%` is gone from the chief's sandbox.
const CHECKED: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

# Round 2 waits until the folder is taken back, which stops the turn and starts it again.
[[turn]]
when = { input_contains = "A task for you: Round 2 of the objective" }
repeat = true
steps = [
  { run = "while [ -e %GRANTED%/g.txt ]; do sleep 0.1; done" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Round two done." } } },
]

# A merge whose check failed is fixed once the folder is taken back, which stops a turn that
# still sees it and starts it again, so the next check runs only after the take-back.
[[turn]]
when = { input_contains = "Its merge failed" }
repeat = true
steps = [
  { run = "while [ -e %GRANTED%/g.txt ]; do sleep 0.1; done" },
  { write = "fixed.txt", content = "fixed" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Fixed.", no_evidence = "This test has no browser." } } },
]

[[turn]]
when = { input_contains = "A task for you: Write the site" }
steps = [
  { write = "site.html", content = "<p>site</p>" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Written.", no_evidence = "This test has no browser." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Report on: " }
repeat = true
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { wait = { on = { merge = "{{input:Report on}}" }, task = "{{input:Current task}}", progress = { note = "Checked.", done = 80 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "did not merge into your branch" }
repeat = true
steps = [
  { call = { wait = { on = { report = "{{input:Task}}" }, task = "{{input:Current task}}", progress = { note = "Back with Site.", done = 50 } } } },
]

[[turn]]
when = { input_contains = "A message from the builder." }
steps = [
  { call = { set_up_project = { name = "Site", intent = "A site.", brief = "One page." } } },
  { call = { message = { to = "builder", body = "set up", attachments = [] } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "A task for you: Ship it" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds the site.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Build the site", ask = "One page.", attachments = [] } }, effort = "low" } }, save = "site" },
  { call = { wait = { on = { report = "{{site.task}}" }, task = "{{input:Task}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Build the site" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "Site", charter = "Writes the site." } }, task = { new = { title = "Write the site", ask = "One page.", attachments = [] } }, effort = "low" } }, save = "site" },
  { call = { wait = { on = { report = "{{site.task}}" }, task = "{{input:Task}}", progress = { note = "Delegated.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "A task for you: Climb" }
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Set up." } } },
]

[[turn]]
when = { input_contains = "A task for you: Round 1 of the objective" }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Round one done." } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"#;

/// A folder granted with `@`, and one the project's setup shows, each holding a file the check
/// or the eval reads.
fn granted_and_shown(env: &Env) -> (PathBuf, PathBuf) {
    let outside = env.dir.path().join("outside");
    let granted = folder(&outside, "granted", &[("g.txt", "the granted file")]);
    let shown = folder(&outside, "shown", &[("s.txt", "the shown file")]);
    (granted, shown)
}

impl Run {
    async fn show(&self, project: ProjectId, shown: &Path) {
        let setup = SandboxSetup {
            show: vec![shown.to_owned()],
            ..SandboxSetup::default()
        };
        self.client
            .change_setting(project, SettingChange::Sandbox(setup))
            .await
            .unwrap();
    }
}

/// The check's runs on the worker's task so far.
fn check_runs(s: &x100_proto::Snapshot, project: ProjectId) -> Option<Vec<CheckRun>> {
    let p = s.projects.get(&project)?;
    let t = p.tasks().find(|t| t.task.title == "Write the site")?;
    let runs = p
        .thread(Target::Task(t.task.id))?
        .iter()
        .filter_map(|e| match &e.said {
            Said::Check(r) => Some(r.clone()),
            _ => None,
        })
        .collect();
    Some(runs)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_check_command_reads_what_is_granted_and_shown_until_a_grant_is_taken_back() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let env = Env::new();
    let (granted, shown) = granted_and_shown(&env);
    let script = CHECKED.replace("%GRANTED%", &granted.display().to_string());
    let run = start(env, &script).await;
    let a = create_project(&run.client, &run.env, "a").await;
    run.show(a, &shown).await;
    run.client
        .change_setting(a, SettingChange::MergeReview(Some(MergeReview::None)))
        .await
        .unwrap();
    let check = CheckCommand {
        command: format!(
            "cat {}/g.txt; cat {}/s.txt; test -e fixed.txt || exit 3",
            granted.display(),
            shown.display()
        ),
        dir: "".into(),
        limit: std::time::Duration::from_secs(60),
        network: false,
        gates: CheckGates::Every,
    };
    run.client
        .change_setting(a, SettingChange::Check(Some(check)))
        .await
        .unwrap();
    run.say(a, &format!("Ship it, with @{}", granted.display()))
        .await;
    let first = run
        .client
        .wait_for(WAIT * 4, |s| check_runs(s, a)?.into_iter().next())
        .await
        .unwrap_or_else(|_| panic!("the worker's merge is checked\n{}", dump(&run.client, a)));
    assert_eq!(first.outcome, CheckOutcome::Failed { exit: Some(3) });
    assert!(
        first.output.contains("the granted file") && first.output.contains("the shown file"),
        "{}",
        first.output
    );

    run.client.revoke_access(a, granted.clone()).await.unwrap();
    let second = run
        .client
        .wait_for(WAIT * 4, |s| check_runs(s, a)?.into_iter().nth(1))
        .await
        .unwrap_or_else(|_| panic!("the change is checked again\n{}", dump(&run.client, a)));
    assert_eq!(second.outcome, CheckOutcome::Passed, "{}", second.output);
    assert!(
        !second.output.contains("the granted file")
            && second.output.contains("No such file or directory")
            && second.output.contains("the shown file"),
        "{}",
        second.output
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_objectives_eval_reads_what_is_granted_and_shown_until_a_grant_is_taken_back() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let env = Env::new();
    let (granted, shown) = granted_and_shown(&env);
    let script = CHECKED.replace("%GRANTED%", &granted.display().to_string());
    let run = start(env, &script).await;
    let a = create_project(&run.client, &run.env, "a").await;
    run.say(a, &format!("Climb, with @{}", granted.display()))
        .await;
    run.client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&a)?;
            let reported = p
                .tasks()
                .all(|t| !matches!(t.state, x100_core::task::TaskState::InProgress(_)));
            (p.project()?.is_set_up() && reported && p.tasks().count() > 0).then_some(())
        })
        .await
        .unwrap_or_else(|_| panic!("the chief sets the project up\n{}", dump(&run.client, a)));
    run.show(a, &shown).await;
    run.client
        .change_setting(a, SettingChange::MergeReview(Some(MergeReview::None)))
        .await
        .unwrap();
    let objective = Objective {
        command: format!(
            "cat {}/g.txt >/dev/null 2>&1 && echo summary: granted; cat {}/s.txt >/dev/null \
             2>&1 && echo summary: shown; echo 1",
            granted.display(),
            shown.display()
        ),
        dir: "".into(),
        direction: Direction::Higher,
        eval_limit: std::time::Duration::from_secs(60),
        round_budget: Money::from_dollars(5),
        round_time: None,
        network: false,
    };
    run.client
        .set_objective(a, Some(objective))
        .await
        .expect("the objective is set");
    let scored = |n: u32| {
        let client = run.client.clone();
        async move {
            client
                .wait_for(WAIT * 2, |s| {
                    s.projects.get(&a)?.round(RoundNo(n))?.scored().cloned()
                })
                .await
                .unwrap_or_else(|_| panic!("round {n} is scored\n{}", dump(&client, a)))
        }
    };
    assert_eq!(scored(1).await.summary, ["granted", "shown"]);
    run.client.revoke_access(a, granted.clone()).await.unwrap();
    assert_eq!(scored(2).await.summary, ["shown"]);
}

/// A warm driver whose next turn is between its sandbox check and its dispatch when the builder
/// takes the grant back: the turn does not start in the sandbox that shows the folder. The
/// daemon's `--hold-turns-dir` holds it there (PRD-87, the builder's msg_01M8J9RTJSJ9MP2YGK0STEM5HY).
#[tokio::test(flavor = "multi_thread")]
async fn a_grant_taken_back_while_a_warm_drivers_turn_is_being_routed_is_gone_in_that_turn() {
    if common::available::skip_without_sandbox() {
        return;
    }
    const HELD: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "FIRST" }
repeat = true
steps = [{ run = "ls %ALBUM% 2>&1; echo MARK-first" }]

[[turn]]
when = { input_contains = "SECOND" }
repeat = true
steps = [{ run = "ls %ALBUM% 2>&1; echo MARK-second" }]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"#;
    let env = Env::new();
    let outside = env.dir.path().join("outside");
    let album = folder(&outside, "album", &[("inside.txt", "in the album\n")]);
    let holds = env.dir.path().join("holds");
    std::fs::create_dir_all(&holds).unwrap();
    std::fs::write(
        env.scripts.join("fake.toml"),
        HELD.replace("%ALBUM%", &album.display().to_string()),
    )
    .unwrap();
    let home = env.dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let mut args = env.daemon_args(Path::new(env!("CARGO_BIN_EXE_x100d-fake-harness")));
    args.extend(["--hold-turns-dir".into(), holds.clone().into()]);
    let daemon = DaemonProc::spawn_adding(args, &[("HOME", home.display().to_string())]);
    let client = env.client().await;
    let run = Run {
        env,
        daemon,
        client,
        home,
    };
    let a = create_project(&run.client, &run.env, "a").await;
    let chief = run.ceo(a).await;

    run.say(a, &format!("FIRST look at @{}", album.display()))
        .await;
    let first = run.until(a, chief, "MARK-first").await;
    assert!(first.contains("inside.txt"), "{first}");

    // The chief's driver is warm. Its next turn is held once its sandbox has been checked.
    std::fs::write(holds.join("hold"), "").unwrap();
    run.say(a, "SECOND look again").await;
    // The daemon says so with a file, which no change of its state announces.
    let until = std::time::Instant::now() + WAIT;
    while !holds.join("held").exists() {
        assert!(
            std::time::Instant::now() < until,
            "the turn was never held\n{}",
            dump(&run.client, a)
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let client = run.client.clone();
    let path = album.clone();
    let revoke = tokio::spawn(async move { client.revoke_access(a, path).await });
    run.client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&a)?;
            p.grants().all(|g| g.grant.path != album).then_some(())
        })
        .await
        .expect("the grant is taken back while the turn is held");
    std::fs::remove_file(holds.join("hold")).unwrap();

    let second = run.until(a, chief, "MARK-second").await;
    let second = &second[second.rfind("MARK-first").unwrap_or(0)..];
    assert!(
        !second.contains("inside.txt") && second.contains("No such file or directory"),
        "the turn after the revoke saw the folder: {second}"
    );
    // No turn started on the driver whose sandbox was made with the folder: it ran the first
    // turn only. Stopped mid-turn by the revoke instead, it may have read the folder first.
    let p = run.client.project(a).unwrap();
    let old = p
        .drivers()
        .filter(|d| d.driver.agent == chief)
        .min_by_key(|d| d.started)
        .expect("the chief's first driver");
    assert_eq!(
        (old.turns, &old.state),
        (
            1,
            &x100_core::driver::DriverState::Ended(x100_core::driver::EndReason::Retired(
                x100_core::driver::RetireReason::SandboxChanged
            ))
        ),
        "a turn started in the sandbox that showed the folder: {old:?}"
    );
    revoke.await.unwrap().expect("the folder is taken back");
    drop(run);
}

/// The project's preview runs in a sandbox of its own, made with what the project showed when it
/// started. Taking a grant back stops it, so nothing of the project reads or writes the folder
/// any more; the builder starts it again from Preview (PRD-87).
#[tokio::test(flavor = "multi_thread")]
async fn a_grant_taken_back_stops_the_preview_that_showed_it() {
    if common::available::skip_without_sandbox() {
        return;
    }
    const PREVIEWED: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "PREVIEW-TEST" }
repeat = true
steps = [
  { call = { start_process = { name = "dev", command = "while true; do date +%s%N > %ALBUM%/alive; sleep 0.1; done & exec python3 -m http.server 18091 --bind 127.0.0.1", port = 18091 } } },
  { call = { stop_process = { name = "dev" } } },
  { run = "echo MARK-recorded" },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"#;
    let env = Env::new();
    let outside = env.dir.path().join("outside");
    let album = folder(&outside, "album", &[("inside.txt", "in the album\n")]);
    let run = start(
        env,
        &PREVIEWED.replace("%ALBUM%", &album.display().to_string()),
    )
    .await;
    let a = create_project(&run.client, &run.env, "a").await;
    let chief = run.ceo(a).await;
    run.say(a, &format!("PREVIEW-TEST with @{}", album.display()))
        .await;
    run.until(a, chief, "MARK-recorded").await;
    run.client
        .wait_for(WAIT, |s| {
            s.projects
                .get(&a)?
                .project()?
                .preview_command
                .as_ref()
                .map(|_| ())
        })
        .await
        .expect("the preview's command is recorded");
    run.client
        .request(x100_proto::StartPreview { project: a })
        .await
        .expect("the preview starts");
    let previewing = |s: &x100_proto::Snapshot| {
        s.projects
            .get(&a)
            .and_then(|p| p.agent(chief))
            .is_some_and(|r| r.processes.keys().any(|n| n.0 == "x100-preview"))
    };
    run.client
        .wait_for(WAIT, |s| previewing(s).then_some(()))
        .await
        .expect("the preview runs");
    // It writes the folder through the grant.
    let until = std::time::Instant::now() + WAIT;
    while !album.join("alive").exists() {
        assert!(
            std::time::Instant::now() < until,
            "the preview never wrote the folder"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    run.client
        .revoke_access(a, album.clone())
        .await
        .expect("the folder is taken back");
    run.client
        .wait_for(WAIT, |s| (!previewing(s)).then_some(()))
        .await
        .unwrap_or_else(|_| panic!("the preview went on\n{}", dump(&run.client, a)));
    let last = std::fs::read_to_string(album.join("alive")).unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert_eq!(
        std::fs::read_to_string(album.join("alive")).unwrap(),
        last,
        "nothing of the project writes the folder any more"
    );
    // The Log says why it stopped, and what the builder does about it.
    let page = run
        .client
        .request(x100_proto::ReadLog {
            log: x100_proto::LogId::Project(a),
            page: x100_proto::Page::OldestFirst {
                after: None,
                limit: 10_000,
            },
        })
        .await
        .unwrap();
    let x100_proto::LogPage::Project { events } = page else {
        panic!("a project's log")
    };
    let stopped = events
        .iter()
        .rfind(|e| {
            matches!(&e.event, x100_core::event::ProjectEvent::ProcessStopped { name, .. }
                if name.0 == "x100-preview")
        })
        .expect("the preview's stop is recorded");
    let state = run.client.project(a).unwrap();
    let daemon = run.client.with_state(|s| s.daemon.clone());
    let files = std::collections::HashMap::new();
    let names = x100_client::wording::Names {
        project: &state,
        daemon: &daemon,
        files: &files,
    };
    let said = x100_client::wording::line(stopped, &names).text;
    assert!(
        said.contains("x100-preview was stopped because you took back a path its sandbox showed"),
        "{said}"
    );
}

/// What a swarm worker (`max_concurrency` above one) and the chief's reflection run on.
const SWARM_AND_REFLECTION: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Reflect on the last piece of work" }
repeat = true
steps = [
  { run = "ls %ALBUM% 2>&1; echo MARK-reflect" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Reflected." } } },
]

# Ahead of the task's own entry: the builder's message may reach the chief with it.
[[turn]]
when = { input_contains = "REFLECT-TEST" }
steps = [{ run = "ls %ALBUM% 2>&1; echo MARK-chief" }]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "A task for you: " }
repeat = true
steps = [{ text = "waiting" }]

# The chief looks at what the message named, then a lead puts two looks at it with one worker
# that runs both at once.
[[turn]]
when = { input_contains = "SWARM-TEST" }
steps = [
  { run = "ls %ALBUM% 2>&1; echo MARK-chief" },
  { call = { set_up_project = { name = "Pictures", intent = "The builder's pictures.", brief = "Look at them." } }, save = "setup" },
  { call = { form_team = { leads = [{ role = "Ops", charter = "Looks at pictures.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Ops}}" }, task = { new = { title = "Look at them", ask = "OPS-LOOK", attachments = [] } }, effort = "low" } }, save = "look" },
  { call = { wait = { on = { report = "{{look.task}}" }, task = "{{setup.task}}", progress = { note = "Ops looks.", done = 20 } } } },
]

# Set up first, so the chief's driver that looks is the one still warm when it reflects.
[[turn]]
when = { input_contains = "SETUP-FIRST" }
steps = [
  { call = { set_up_project = { name = "Pictures", intent = "The builder's pictures.", brief = "Look at them." } } },
]


[[turn]]
when = { start_pack_contains = "ROLE: Ops\n", input_contains = "OPS-LOOK" }
steps = [
  { call = { create_worker = { role = "Looker", charter = "Looks at one picture at a time.", manager = false, max_concurrency = 2 } }, save = "w" },
  { call = { delegate = { to = { child = "{{w.agent}}" }, task = { new = { title = "Look one", ask = "LOOK-ONE", attachments = [] } }, effort = "low" } }, save = "one" },
  { call = { delegate = { to = { child = "{{w.agent}}" }, task = { new = { title = "Look two", ask = "LOOK-TWO", attachments = [] } }, effort = "low" } }, save = "two" },
  { call = { wait = { on = { report = "{{one.task}}" }, task = "{{input:Task}}", progress = { note = "Looker looks.", done = 20 } } } },
]

# A comment on its task wakes the worker on that task to look again.
[[turn]]
when = { start_pack_contains = "ROLE: Looker\n", input_contains = "AGAIN" }
repeat = true
steps = [{ run = "ls %ALBUM% 2>&1; echo MARK-again" }]

[[turn]]
when = { start_pack_contains = "ROLE: Looker\n", input_contains = "LOOK-ONE" }
steps = [
  { run = "ls %ALBUM% 2>&1; echo MARK-one" },
  { call = { schedule = { when = { once = { at = 4102444800000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "later" } } } }, save = "job" },
  { call = { wait = { on = { job = "{{job.job}}" }, task = "{{input:Task}}", progress = { note = "Looked.", done = 50 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Looker\n", input_contains = "LOOK-TWO" }
steps = [
  { run = "ls %ALBUM% 2>&1; echo MARK-two" },
  { call = { schedule = { when = { once = { at = 4102444800000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "later" } } } }, save = "job" },
  { call = { wait = { on = { job = "{{job.job}}" }, task = "{{input:Task}}", progress = { note = "Looked.", done = 50 } } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"#;

/// The builder's ask (msg_01M8M0NE7ET5PG487T1HYBF7Y4): a swarm worker, one with more than one
/// task under way at once, each on a driver and sandbox of its own, loses a folder taken back
/// before its next turn on either task, through the same `turn()` and check as any agent's.
#[tokio::test(flavor = "multi_thread")]
async fn a_grant_taken_back_is_gone_from_a_swarm_workers_next_turn_on_its_task() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let env = Env::new();
    let outside = env.dir.path().join("outside");
    let album = folder(&outside, "album", &[("inside.txt", "in the album\n")]);
    let script = SWARM_AND_REFLECTION.replace("%ALBUM%", &album.display().to_string());
    let run = start(env, &script).await;
    let a = create_project(&run.client, &run.env, "a").await;
    run.say(a, &format!("SWARM-TEST with @{}", album.display()))
        .await;
    let looker = run
        .client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&a)?;
            p.agents().find(|r| r.role == "Looker").map(|r| r.id)
        })
        .await
        .expect("the lead made the worker");
    for mark in ["MARK-one", "MARK-two"] {
        let said = run.until(a, looker, mark).await;
        assert!(said.contains("inside.txt"), "{mark}: {said}");
    }
    // Both looks were under way at once, each on a driver of its own task.
    let p = run.client.project(a).unwrap();
    let tasks: std::collections::BTreeSet<_> = p
        .drivers()
        .filter(|d| d.driver.agent == looker)
        .filter_map(|d| d.driver.task)
        .collect();
    assert_eq!(tasks.len(), 2, "a driver per task");

    run.client
        .revoke_access(a, album.clone())
        .await
        .expect("the folder is taken back");
    let one = p
        .tasks()
        .find(|t| t.task.title == "Look one")
        .expect("the first look")
        .task
        .id;
    run.client
        .request(PostComment {
            project: a,
            on: Target::Task(one),
            body: "AGAIN, please".into(),
            in_reply_to: None,
            at: None,
            evidence: vec![],
        })
        .await
        .unwrap();
    let said = run.until(a, looker, "MARK-again").await;
    let said = &said[said
        .rfind("MARK-two")
        .max(said.rfind("MARK-one"))
        .unwrap_or(0)..];
    assert!(
        !said.contains("inside.txt") && said.contains("No such file or directory"),
        "the swarm worker's next turn saw the folder: {said}"
    );
    let p = run.client.project(a).unwrap();
    let again = p
        .drivers()
        .filter(|d| d.driver.agent == looker)
        .max_by_key(|d| d.started)
        .expect("the driver of the look again");
    assert_eq!(
        again.driver.task,
        Some(one),
        "it ran on the task commented on"
    );
}

/// The builder's ask: the chief's reflection, a task in its inbox like any other, runs in a
/// sandbox that no longer shows a folder taken back before it.
#[tokio::test(flavor = "multi_thread")]
async fn a_grant_taken_back_is_gone_from_the_chiefs_reflection() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let env = Env::new();
    let outside = env.dir.path().join("outside");
    let album = folder(&outside, "album", &[("inside.txt", "in the album\n")]);
    let script = SWARM_AND_REFLECTION.replace("%ALBUM%", &album.display().to_string());
    let run = start(env, &script).await;
    let a = create_project(&run.client, &run.env, "a").await;
    let chief = run.ceo(a).await;
    run.say(a, "SETUP-FIRST").await;
    run.client
        .wait_for(WAIT, |s| {
            s.projects.get(&a)?.project()?.identity.as_ref().map(|_| ())
        })
        .await
        .expect("the project is set up");
    run.say(a, &format!("REFLECT-TEST with @{}", album.display()))
        .await;
    let said = run.until(a, chief, "MARK-chief").await;
    assert!(said.contains("inside.txt"), "{said}");
    // The driver that looked is warm, with its sandbox showing the folder.
    let looked = run
        .client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&a)?;
            p.drivers()
                .filter(|d| d.driver.agent == chief)
                .max_by_key(|d| d.started)
                .filter(|d| d.state == x100_core::driver::DriverState::Warm)
                .map(|d| d.driver.id)
        })
        .await
        .expect("the chief's driver is warm");

    run.client
        .revoke_access(a, album.clone())
        .await
        .expect("the folder is taken back");
    run.client.reflect(a).await.expect("reflect now");
    let said = run.until(a, chief, "MARK-reflect").await;
    let said = &said[said.rfind("MARK-chief").unwrap_or(0)..];
    assert!(
        !said.contains("inside.txt") && said.contains("No such file or directory"),
        "the reflection saw the folder: {said}"
    );
    let p = run.client.project(a).unwrap();
    let old = p.driver(looked).expect("the driver that looked");
    assert!(
        !matches!(
            old.state,
            x100_core::driver::DriverState::Warm | x100_core::driver::DriverState::Running
        ),
        "the reflection ran on the driver whose sandbox showed the folder: {old:?}"
    );
}
