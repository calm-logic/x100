mod common;

use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use common::*;
use x100_client::{Client, ClientError, Options};
use x100_core::id::{AgentId, ProjectId, RunId};
use x100_core::repo_file::{CREDENTIAL_REFUSAL, FileKind, TEXT_PAGE};
use x100_proto::*;

struct Opened {
    env: Env,
    stop: x100d::Stop,
    task: tokio::task::JoinHandle<x100d::Ended>,
    client: Client,
    project: ProjectId,
    dir: PathBuf,
    log: x100_store::ProjectLog,
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

async fn open() -> Opened {
    let env = Env::new();
    let dir = PathBuf::from(env.project_dir("files"));
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    commit_files(
        &dir,
        &[
            ("src/main.rs", "fn main() {}\n"),
            ("docs/guide.md", "# Guide\n"),
            ("web/.env", "KEY=never\n"),
        ],
        "Files",
    );
    std::fs::write(dir.join("logo.png"), PNG).unwrap();
    std::fs::write(dir.parent().unwrap().join("outside.txt"), "outside\n").unwrap();
    symlink("../outside.txt", dir.join("out")).unwrap();
    symlink("web/.env", dir.join("notes.txt")).unwrap();
    symlink("docs/guide.md", dir.join("guide")).unwrap();
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-qm", "Links and a logo"]);

    let daemon = x100d::Daemon::start(env.config())
        .await
        .expect("the daemon starts");
    let stop = daemon.stop_handle();
    let handle = daemon.handle();
    let task = tokio::spawn(daemon.run());
    let mut o = Options::new(env.socket(), "test");
    o.startup_timeout = WAIT;
    let client = Client::connect(o).await.unwrap();
    uncontained_if_no_sandbox(&client).await;
    let project = create_project(&client, &env, "files").await;
    let log = handle.project_log(project).unwrap();
    Opened {
        env,
        stop,
        task,
        client,
        project,
        dir,
        log,
    }
}

impl Opened {
    async fn read(&self, path: &str, from: FileFrom) -> Result<PathContent, ClientError> {
        self.read_at(path, from, 0).await
    }

    async fn read_at(
        &self,
        path: &str,
        from: FileFrom,
        offset: u64,
    ) -> Result<PathContent, ClientError> {
        self.client
            .request(ReadPath {
                project: self.project,
                path: path.into(),
                from,
                offset,
            })
            .await
    }

    async fn refused(&self, path: &str, from: FileFrom) -> String {
        match self.read(path, from).await {
            Err(ClientError::Rpc(e)) => {
                assert_eq!(e.code, ErrorCode::Rejected, "{path}: {e}");
                e.message
            }
            other => panic!("{path} is read: {other:?}"),
        }
    }

    fn lead(&self) -> AgentId {
        let p = self.client.project(self.project).unwrap();
        p.project().expect("the project").lead
    }

    async fn finish(self) {
        drop(self.env);
        self.stop.now();
        self.task.await.unwrap();
    }
}

fn worktree(dir: &Path, agent: AgentId) -> PathBuf {
    let wt = dir
        .join(".x100/worktrees")
        .join(x100_store::short_id(agent));
    std::fs::create_dir_all(wt.join("src")).unwrap();
    wt
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_run_worktrees_for_one_worker_stay_distinct_and_a_swept_run_follows_main() {
    use x100_core::agent::Agent;
    use x100_core::effort::Effort;
    use x100_core::event::ProjectEvent;
    use x100_core::id::TaskId;
    use x100_core::party::{Actor, Party};
    use x100_core::run::{Run, RunPurpose};
    use x100_core::task::{Assignment, Opening, Task};

    let o = open().await;
    let agent = AgentId::from_u128(80);
    let runs = [RunId::from_u128(81), RunId::from_u128(82)];
    let mut events = vec![(
        Actor::Daemon,
        ProjectEvent::AgentAdded(Agent {
            id: agent,
            name: "Files worker".into(),
        }),
    )];
    for (i, id) in runs.into_iter().enumerate() {
        let task = TaskId::from_u128(83 + i as u128);
        events.extend([
            (
                Actor::Builder,
                ProjectEvent::TaskOpened {
                    task: Task {
                        id: task,
                        title: format!("Files task {i}"),
                        ask: "Inspect a file".into(),
                        part: None,
                        conversation: None,
                        raised_by: Party::Builder,
                        attachments: vec![],
                        parent: None,
                        specs: vec![],
                        codebases: vec![],
                    },
                    opening: Opening::Delegated(Assignment::new(
                        Party::Builder,
                        agent,
                        Effort::Medium,
                    )),
                },
            ),
            (
                Actor::Daemon,
                ProjectEvent::RunOpened(Run {
                    id,
                    agent,
                    task: Some(task),
                    purpose: RunPurpose::Work,
                    parent: None,
                    continues: None,
                }),
            ),
        ]);
    }
    o.log.append_all(events).unwrap();
    let git = x100_store::Git::new(o.dir.clone());
    let [first, second] = runs.map(|run| git.run_worktree_path(agent, run));
    let path = "src/main.rs";
    for (dir, text) in [(&first, "first run\n"), (&second, "second run\n")] {
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join(path), text).unwrap();
    }
    let shared = worktree(&o.dir, agent);
    std::fs::write(shared.join(path), "shared worktree\n").unwrap();

    let source = |run| FileFrom::Run { agent, run };
    let abs = [&first, &second].map(|root| root.join(path).to_str().unwrap().to_owned());
    let find = |run, paths, readable| {
        o.client.request(FindPaths {
            project: o.project,
            from: source(run),
            paths,
            readable,
        })
    };
    let found = |from| {
        Some(FoundPath {
            path: path.into(),
            from,
        })
    };
    for (i, run) in runs.into_iter().enumerate() {
        let inputs = vec![path.into(), abs[i].clone(), abs[1 - i].clone()];
        for readable in [true, false] {
            let links = find(run, inputs.clone(), readable).await.unwrap();
            assert_eq!(links.found, [found(source(run)), found(source(run)), None]);
        }
        let file = o.read(path, source(run)).await.unwrap();
        let real = std::fs::canonicalize(&abs[i]).unwrap();
        assert_eq!(file.absolute, real.to_str().unwrap());
        assert_eq!(file.read_from.place(), source(run));
        assert_eq!(
            file.data.0,
            [b"first run\n".as_slice(), b"second run\n".as_slice()][i]
        );
    }
    std::fs::remove_dir_all(&first).unwrap();
    let links = find(
        runs[0],
        vec![path.into(), abs[0].clone(), abs[1].clone()],
        true,
    )
    .await
    .unwrap();
    assert_eq!(
        links.found,
        [found(FileFrom::Main), found(FileFrom::Main), None]
    );
    let file = o.read(path, source(runs[0])).await.unwrap();
    assert_eq!(file.read_from.place(), FileFrom::Main);
    assert_eq!(file.data.0, b"fn main() {}\n");
    assert!(matches!(
        o.read_at(path, source(runs[0]), 1).await,
        Err(ClientError::Rpc(e)) if e.code == ErrorCode::NotFound
    ));
    assert_eq!(
        o.read(path, source(runs[1])).await.unwrap().data.0,
        b"second run\n"
    );
    assert_ne!(o.lead(), agent);
    let wrong_agent = FileFrom::Run {
        agent: o.lead(),
        run: runs[1],
    };
    let rejected = o.read(path, wrong_agent).await;
    assert!(
        matches!(&rejected, Err(ClientError::Rpc(e)) if e.code == ErrorCode::NotFound),
        "{rejected:?}"
    );
    o.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_is_read_at_mains_head_with_its_kind_size_and_commit() {
    let o = open().await;
    let head = git(&o.dir, &["rev-parse", "HEAD"]).trim().to_owned();
    let read = o.read("./src//main.rs", FileFrom::Main).await.unwrap();
    assert_eq!(read.path, "src/main.rs");
    assert_eq!(read.data.0, b"fn main() {}\n");
    assert_eq!(
        (read.size, read.kind, read.cut),
        (13, FileKind::Text, false)
    );
    assert_eq!(
        read.read_from,
        ReadFrom::Main {
            commit: x100_core::git::CommitId(head)
        }
    );
    assert_eq!(
        read.absolute,
        o.dir.join("src/main.rs").display().to_string()
    );

    let logo = o.read("logo.png", FileFrom::Main).await.unwrap();
    assert_eq!(
        (logo.kind, logo.media_type.as_str()),
        (FileKind::Image, "image/png")
    );
    assert_eq!(logo.data.0, PNG);

    let linked = o.read("guide", FileFrom::Main).await.unwrap();
    assert_eq!(
        (linked.path.as_str(), linked.kind),
        ("docs/guide.md", FileKind::Markdown),
        "a link inside the tree is followed to its file"
    );
    let missing = o.read("src/gone.rs", FileFrom::Main).await;
    assert!(
        matches!(missing, Err(ClientError::Rpc(ref e)) if e.code == ErrorCode::NotFound),
        "{missing:?}"
    );
    o.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_path_that_climbs_leaves_by_a_link_or_names_credentials_is_refused_saying_why() {
    let o = open().await;
    let up = o.refused("src/../../outside.txt", FileFrom::Main).await;
    assert!(up.contains("`..`"), "{up}");
    let out = o.refused("out", FileFrom::Main).await;
    assert!(out.contains("leaves the repository"), "{out}");
    for path in ["web/.env", "notes.txt", ".git/config"] {
        let why = o.refused(path, FileFrom::Main).await;
        assert!(why.starts_with(CREDENTIAL_REFUSAL), "{path}: {why}");
    }

    let lead = o.lead();
    let wt = worktree(&o.dir, lead);
    std::fs::write(wt.join(".env.local"), "KEY=never\n").unwrap();
    symlink(o.dir.parent().unwrap().join("outside.txt"), wt.join("away")).unwrap();
    symlink(".env.local", wt.join("innocent.txt")).unwrap();
    let from = FileFrom::Worktree { agent: lead };
    let away = o.refused("away", from).await;
    assert!(away.contains("leaves the worktree"), "{away}");
    for path in [".env.local", "innocent.txt"] {
        let why = o.refused(path, from).await;
        assert!(why.starts_with(CREDENTIAL_REFUSAL), "{path}: {why}");
    }
    let up = o.refused("../../../../outside.txt", from).await;
    assert!(up.contains("`..`"), "{up}");
    o.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worktree_is_read_as_it_is_now_and_long_text_comes_in_pages_cut_at_a_line() {
    let o = open().await;
    let lead = o.lead();
    let wt = worktree(&o.dir, lead);
    std::fs::write(wt.join("src/main.rs"), "fn main() { edited(); }\n").unwrap();
    let line = "a,b,\"c, quoted\"\n";
    let rows = (TEXT_PAGE as usize / line.len()) + 10;
    std::fs::write(wt.join("rows.csv"), line.repeat(rows)).unwrap();
    std::fs::write(wt.join("blob.bin"), [0u8, 1, 2, 255]).unwrap();
    let from = FileFrom::Worktree { agent: lead };

    let read = o.read("src/main.rs", from).await.unwrap();
    assert_eq!(read.data.0, b"fn main() { edited(); }\n");
    assert_eq!(read.read_from, ReadFrom::Worktree { agent: lead });
    assert_eq!(read.absolute, wt.join("src/main.rs").display().to_string());

    let first = o.read("rows.csv", from).await.unwrap();
    assert_eq!(first.kind, FileKind::Csv);
    assert!(first.cut);
    assert!(first.data.0.len() as u64 <= TEXT_PAGE);
    assert!(first.data.0.ends_with(b"\n"), "a page ends at a line's end");
    let next = o
        .read_at("rows.csv", from, first.data.0.len() as u64)
        .await
        .unwrap();
    assert!(!next.cut);
    assert_eq!(
        first.data.0.len() + next.data.0.len(),
        line.len() * rows,
        "the pages make the file"
    );

    let blob = o.read("blob.bin", from).await.unwrap();
    assert_eq!(
        (blob.kind, blob.size, blob.data.0.len()),
        (FileKind::Other, 4, 0)
    );

    let words = |e: ClientError| match e {
        ClientError::Rpc(e) => (e.code, e.message),
        other => panic!("{other}"),
    };
    let guide = o.read("docs/guide.md", from).await.unwrap();
    assert_eq!(guide.data.0, b"# Guide\n", "what it lacks is read at main");
    assert!(matches!(guide.read_from, ReadFrom::Main { .. }));
    let later = words(o.read_at("docs/guide.md", from, 2).await.unwrap_err());
    assert_eq!(
        later.0,
        ErrorCode::NotFound,
        "a later page is never another file's"
    );
    std::fs::remove_dir_all(&wt).unwrap();
    let landed = o.read("src/main.rs", from).await.unwrap();
    assert_eq!(landed.data.0, b"fn main() {}\n");
    assert!(matches!(landed.read_from, ReadFrom::Main { .. }));
    let nowhere = words(o.read("rows.csv", from).await.unwrap_err());
    assert_eq!(
        nowhere,
        (
            ErrorCode::NotFound,
            "the agent has no worktree now".to_owned()
        )
    );
    o.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn paths_named_in_text_are_found_in_one_call_and_unknown_ones_are_not() {
    let o = open().await;
    let lead = o.lead();
    let wt = worktree(&o.dir, lead);
    std::fs::write(wt.join("src/new.rs"), "new\n").unwrap();
    std::fs::write(wt.join("logo.png"), PNG).unwrap();
    std::fs::write(wt.join(".env.local"), "KEY=never\n").unwrap();
    symlink(
        o.dir.parent().unwrap().join("outside.txt"),
        wt.join("away.txt"),
    )
    .unwrap();
    let paths: Vec<String> = [
        "src/main.rs",
        "src/new.rs",
        "src/gone.rs",
        "../etc/passwd",
        "web/.env",
        &o.dir.join("docs/guide.md").display().to_string(),
        &wt.join("src/new.rs").display().to_string(),
        &wt.join("docs/guide.md").display().to_string(),
        "/etc/passwd",
    ]
    .map(String::from)
    .into();
    let found = o
        .client
        .request(FindPaths {
            readable: false,
            project: o.project,
            from: FileFrom::Worktree { agent: lead },
            paths: paths.clone(),
        })
        .await
        .unwrap()
        .found;
    let at = |path: &str, from| {
        Some(FoundPath {
            path: path.into(),
            from,
        })
    };
    let wt_from = FileFrom::Worktree { agent: lead };
    assert_eq!(
        found,
        [
            at("src/main.rs", FileFrom::Main),
            at("src/new.rs", wt_from),
            None,
            None,
            at("web/.env", FileFrom::Main),
            at("docs/guide.md", FileFrom::Main),
            at("src/new.rs", wt_from),
            at("docs/guide.md", FileFrom::Main),
            None,
        ]
    );
    let on_main = o
        .client
        .request(FindPaths {
            readable: false,
            project: o.project,
            from: FileFrom::Main,
            paths: ["logo.png", "src/new.rs", "src/gone.rs", "../etc/passwd"]
                .map(String::from)
                .into(),
        })
        .await
        .unwrap();
    assert_eq!(
        on_main.found,
        [
            at("logo.png", FileFrom::Main),
            at("src/new.rs", wt_from),
            None,
            None
        ],
        "what main lacks is looked for in the project lead's worktree"
    );
    for path in [".env.local", "away.txt"] {
        let found = o
            .client
            .request(FindPaths {
                readable: false,
                project: o.project,
                from: FileFrom::Main,
                paths: vec![path.into()],
            })
            .await
            .unwrap()
            .found;
        assert_eq!(found, [at(path, wt_from)]);
        o.refused(path, wt_from).await;
    }

    symlink("src/new.rs", wt.join("alias.rs")).unwrap();
    symlink(".env.local", wt.join("private.txt")).unwrap();
    let readable = o
        .client
        .request(FindPaths {
            readable: true,
            project: o.project,
            from: wt_from,
            paths: [
                "alias.rs",
                "guide",
                &wt.join("src/new.rs").display().to_string(),
                &o.dir.join("src/main.rs").display().to_string(),
                &wt.join("docs/guide.md").display().to_string(),
                "src",
                "web/.env",
                "private.txt",
                "notes.txt",
                "away.txt",
                "out",
                "/outside.txt",
            ]
            .map(String::from)
            .into(),
        })
        .await
        .unwrap();
    assert_eq!(
        readable.found,
        [
            at("src/new.rs", wt_from),
            at("docs/guide.md", FileFrom::Main),
            at("src/new.rs", wt_from),
            at("src/main.rs", FileFrom::Main),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        ]
    );
    o.finish().await;
}
