mod common;

use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use common::*;
use x100_client::{Client, ClientError, Options};
use x100_core::git::CommitId;
use x100_core::id::{AgentId, ProjectId, RunId};
use x100_core::repo_file::{CREDENTIAL_REFUSAL, FileKind, TEXT_PAGE};
use x100_core::review::{FileBody, LineKind};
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

impl Opened {
    async fn list(&self, path: &str, from: FileFrom) -> Result<Folder, ClientError> {
        self.client
            .request(ListFolder {
                project: self.project,
                path: path.into(),
                from,
            })
            .await
    }

    async fn history(&self, head: Option<&str>, skip: u32) -> Result<History, ClientError> {
        self.client
            .request(ReadHistory {
                project: self.project,
                head: head.map(|id| CommitId(id.to_owned())),
                skip,
            })
            .await
    }

    async fn commit(&self, commit: &str, page: usize) -> Result<CommitDiff, ClientError> {
        self.client
            .request(ReadCommit {
                project: self.project,
                commit: CommitId(commit.to_owned()),
                page,
            })
            .await
    }

    fn head(&self) -> String {
        git(&self.dir, &["rev-parse", "HEAD"]).trim().to_owned()
    }
}

fn code<T: std::fmt::Debug>(answer: Result<T, ClientError>) -> (ErrorCode, String) {
    match answer {
        Err(ClientError::Rpc(e)) => (e.code, e.message),
        other => panic!("an error was expected: {other:?}"),
    }
}

fn entries(folder: &Folder) -> Vec<(&str, EntryKind)> {
    folder
        .entries
        .iter()
        .map(|e| (e.name.as_str(), e.kind))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_folder_lists_one_level_of_main_and_counts_the_credentials_it_leaves_out() {
    let o = open().await;
    std::fs::create_dir_all(o.dir.join("tree")).unwrap();
    symlink("b.txt", o.dir.join("tree/link")).unwrap();
    commit_files(
        &o.dir,
        &[
            ("tree/b.txt", "b\n"),
            ("tree/A.txt", "a\n"),
            ("tree/deep/x.txt", "x\n"),
            ("tree/.env", "KEY=never\n"),
            ("tree/server.pem", "never\n"),
        ],
        "A tree",
    );
    for path in ["tree", "./tree/", "tree//"] {
        let folder = o.list(path, FileFrom::Main).await.unwrap();
        assert_eq!(folder.path, "tree");
        assert_eq!(
            entries(&folder),
            [
                ("deep", EntryKind::Folder),
                ("A.txt", EntryKind::File),
                ("b.txt", EntryKind::File),
                ("link", EntryKind::Link),
            ]
        );
        assert_eq!((folder.withheld, folder.cut), (2, false));
        assert_eq!(
            folder.read_from,
            ReadFrom::Main {
                commit: CommitId(o.head())
            }
        );
    }
    let top = o.list("", FileFrom::Main).await.unwrap();
    assert_eq!(top.path, "");
    assert!(entries(&top).contains(&("tree", EntryKind::Folder)));

    let (why, said) = code(o.list("tree/../..", FileFrom::Main).await);
    assert_eq!(why, ErrorCode::Rejected);
    assert!(said.contains("`..`"), "{said}");
    let (why, _) = code(o.list(".git", FileFrom::Main).await);
    assert_eq!(why, ErrorCode::Rejected);
    for path in ["gone", "tree/b.txt", "tree/link"] {
        let (why, _) = code(o.list(path, FileFrom::Main).await);
        assert_eq!(why, ErrorCode::NotFound, "{path}");
    }
    o.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worktrees_folder_is_listed_as_it_is_now_and_never_answered_from_main() {
    let o = open().await;
    let lead = o.lead();
    let wt = worktree(&o.dir, lead);
    std::fs::write(wt.join("src/new.rs"), "fn new() {}\n").unwrap();
    std::fs::write(wt.join("src/.env.local"), "KEY=never\n").unwrap();
    if !wt.join(".git").exists() {
        std::fs::write(wt.join(".git"), "gitdir: nowhere\n").unwrap();
    }
    symlink(o.dir.parent().unwrap(), wt.join("away")).unwrap();
    let from = FileFrom::Worktree { agent: lead };
    let folder = o.list("src", from).await.unwrap();
    assert!(entries(&folder).contains(&("new.rs", EntryKind::File)));
    assert!(!folder.entries.iter().any(|e| e.name == ".env.local"));
    assert_eq!(folder.withheld, 1);
    assert_eq!(folder.read_from, ReadFrom::Worktree { agent: lead });
    let top = o.list("", from).await.unwrap();
    assert!(entries(&top).contains(&("src", EntryKind::Folder)));
    assert!(entries(&top).contains(&("away", EntryKind::Link)));
    assert!(!top.entries.iter().any(|e| e.name == ".git"));

    commit_files(&o.dir, &[("landed/a.txt", "a\n")], "Only on main");
    o.list("landed", FileFrom::Main).await.unwrap();
    let (why, _) = code(o.list("landed", from).await);
    assert_eq!(why, ErrorCode::NotFound);
    let (why, said) = code(o.list("away", from).await);
    assert_eq!(why, ErrorCode::Rejected);
    assert!(said.contains("leaves the worktree"), "{said}");
    o.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn history_pages_stay_on_the_head_they_began_at_and_take_no_other_name() {
    let o = open().await;
    for n in 0..55 {
        let message = format!("Change {n}");
        git(&o.dir, &["commit", "-q", "--allow-empty", "-m", &message]);
    }
    let head = o.head();
    let count = git(&o.dir, &["rev-list", "--count", "HEAD"]);
    let count: usize = count.trim().parse().unwrap();
    let first = o.history(None, 0).await.unwrap();
    assert_eq!((first.head.0.as_str(), first.skip), (head.as_str(), 0));
    assert_eq!((first.commits.len(), first.more), (50, true));
    assert_eq!(first.commits[0].subject, "Change 54");

    commit_files(&o.dir, &[("moved.txt", "x\n")], "Main moves");
    let rest = o.history(Some(&head), 50).await.unwrap();
    assert_eq!((rest.head.0.as_str(), rest.skip), (head.as_str(), 50));
    assert_eq!((rest.commits.len(), rest.more), (count - 50, false));
    assert_eq!(rest.commits[0].subject, "Change 4");
    let now = o.history(None, 0).await.unwrap();
    assert_eq!(now.commits[0].subject, "Main moves");

    git(&o.dir, &["checkout", "-q", "-b", "side"]);
    commit_files(&o.dir, &[("side.txt", "x\n")], "Not on main");
    let side = o.head();
    git(&o.dir, &["checkout", "-q", "main"]);
    let tree = format!("{head}^{{tree}}");
    let hidden = git(
        &o.dir,
        &["commit-tree", "-p", &head, "-m", "Set aside", &tree],
    );
    let hidden = hidden.trim().to_owned();
    git(&o.dir, &["update-ref", "refs/stash", &hidden]);
    let other = create_project(&o.client, &o.env, "other").await;
    let other_dir = code_dir(&o.client, other).await;
    let foreign = git(&other_dir, &["rev-parse", "HEAD"]);
    let nowhere = "0".repeat(40);
    let names = vec![
        side[..7].to_owned(),
        head.clone(),
        foreign.trim()[..7].to_owned(),
        "0000000".into(),
        hidden[..7].to_owned(),
        "--all".into(),
        "main".into(),
    ];
    let found = o
        .client
        .request(FindCommits {
            project: o.project,
            names,
        })
        .await
        .unwrap()
        .found;
    let held = |id: &str| Some(CommitId(id.to_owned()));
    assert_eq!(
        found,
        [held(&side), held(&head), None, None, None, None, None]
    );
    assert_eq!(
        o.commit(&side, 0).await.unwrap().commit.subject,
        "Not on main"
    );
    let (why, _) = code(o.history(Some(&side), 0).await);
    assert_eq!(why, ErrorCode::NotFound);
    for unknown in [foreign.trim(), nowhere.as_str(), hidden.as_str()] {
        let (why, _) = code(o.history(Some(unknown), 0).await);
        assert_eq!(why, ErrorCode::NotFound, "{unknown}");
        let (why, _) = code(o.commit(unknown, 0).await);
        assert_eq!(why, ErrorCode::NotFound, "{unknown}");
    }
    let parent = format!("{head}^");
    for name in [
        "main",
        "HEAD",
        "side",
        &head[..12],
        parent.as_str(),
        "--all",
        "",
    ] {
        let (why, _) = code(o.history(Some(name), 0).await);
        assert_eq!(why, ErrorCode::Rejected, "{name}");
        let (why, _) = code(o.commit(name, 0).await);
        assert_eq!(why, ErrorCode::Rejected, "{name}");
    }
    o.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_commit_is_read_with_its_files_and_lines_and_the_repository_stays_as_it_was() {
    let o = open().await;
    let before_it = o.head();
    commit_files(
        &o.dir,
        &[("src/main.rs", "fn main() { run() }\n")],
        "Run it\n\nIt did nothing before.",
    );
    let head = o.head();
    git(&o.dir, &["checkout", "-q", "-b", "side", &before_it]);
    commit_files(&o.dir, &[("side.txt", "side\n")], "Beside it");
    let side = o.head();
    git(&o.dir, &["checkout", "-q", "main"]);
    git(&o.dir, &["merge", "-q", "--no-ff", "-m", "Both", "side"]);
    let merge = o.head();
    let root = git(&o.dir, &["rev-list", "--max-parents=0", "HEAD"]);
    let state = || {
        [
            git(&o.dir, &["rev-parse", "main", "side"]),
            git(&o.dir, &["status", "--porcelain"]),
            git(&o.dir, &["symbolic-ref", "HEAD"]),
        ]
    };
    let before = state();

    let read = o.commit(&head, 0).await.unwrap();
    assert_eq!(read.commit.commit.0, head);
    assert_eq!(read.commit.subject, "Run it");
    assert_eq!(read.commit.author, "Builder");
    assert_eq!(read.message.trim(), "It did nothing before.");
    assert_eq!(read.base, Some(CommitId(before_it)));
    let total = ChangeTotal {
        files: 1,
        added: 1,
        removed: 1,
    };
    assert_eq!((read.total, read.page, read.pages), (total, 0, 1));
    assert_eq!(read.changed[0].path, "src/main.rs");
    let FileBody::Hunks(hunks) = &read.files[0].body else {
        panic!("{:?}", read.files[0].body)
    };
    let lines: Vec<(LineKind, &str)> = hunks[0]
        .lines
        .iter()
        .map(|l| (l.kind, l.text.as_str()))
        .collect();
    assert_eq!(
        lines,
        [
            (LineKind::Removed, "fn main() {}"),
            (LineKind::Added, "fn main() { run() }"),
        ]
    );

    let read = o.commit(&merge, 0).await.unwrap();
    let parents = [CommitId(head.clone()), CommitId(side)];
    assert_eq!(read.commit.parents, parents);
    assert_eq!(read.base, Some(CommitId(head.clone())));
    let paths: Vec<&str> = read.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        paths,
        ["side.txt"],
        "a merge is read against its first parent"
    );

    let read = o.commit(root.trim(), 0).await.unwrap();
    assert_eq!(read.base, None);
    assert!(read.commit.parents.is_empty());
    let withheld = read.files.iter().find(|f| f.path == "web/.env").unwrap();
    assert_eq!(withheld.body, FileBody::Credentials);
    assert!(!format!("{read:?}").contains("never"));

    assert_eq!(code(o.commit(&head, 7).await).0, ErrorCode::NotFound);
    assert_eq!(state(), before);
    o.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn folders_and_history_are_read_without_taking_a_sandboxs_commit() {
    let o = open().await;
    let repository = x100_store::Git::new(&o.dir);
    let agent = AgentId::from_u128(90);
    let branch = format!("x100/{agent}");
    let wt = repository.create_worktree(agent, &branch, "main").unwrap();
    let private = repository.private_for(&wt, &branch).unwrap();
    let made = git(
        &o.dir,
        &["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", "Inside"],
    );
    let own = private.refs.join("heads").join(&branch);
    std::fs::write(&own, format!("{made}\n")).unwrap();
    commit_files(&o.dir, &[("later.txt", "later\n")], "Main moves");
    let upstream = private.common.with_file_name("upstream").join("main");
    let state = || {
        [
            git(&o.dir, &["for-each-ref"]),
            std::fs::read_to_string(&upstream).unwrap(),
            std::fs::read_to_string(&own).unwrap(),
        ]
    };
    let before = state();

    let lead = o.lead();
    worktree(&o.dir, lead);
    o.list("", FileFrom::Main).await.unwrap();
    o.list("src", FileFrom::Main).await.unwrap();
    let from = FileFrom::Worktree { agent: lead };
    o.list("src", from).await.unwrap();
    let head = o.head();
    o.history(None, 0).await.unwrap();
    o.history(Some(&head), 0).await.unwrap();
    o.commit(&head, 0).await.unwrap();
    assert_eq!(code(o.commit(&made, 0).await).0, ErrorCode::NotFound);
    assert_eq!(state(), before);

    assert_eq!(repository.resolve(&branch).unwrap().0, made);
    assert_ne!(state(), before, "there was a commit to take");
    o.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_submodule_in_a_worktree_is_named_as_one_and_not_listed() {
    let o = open().await;
    let lead = o.lead();
    let wt = worktree(&o.dir, lead);
    git(&wt, &["init", "-q"]);
    std::fs::create_dir_all(wt.join("vendor/lib/deep")).unwrap();
    std::fs::create_dir_all(wt.join("vendor/plain")).unwrap();
    std::fs::write(wt.join("vendor/lib/a.txt"), "a\n").unwrap();
    symlink("vendor/lib", wt.join("lib")).unwrap();
    let link = format!("160000,{},vendor/lib", o.head());
    git(&wt, &["update-index", "--add", "--cacheinfo", &link]);

    let from = FileFrom::Worktree { agent: lead };
    let folder = o.list("vendor", from).await.unwrap();
    assert_eq!(
        entries(&folder),
        [("plain", EntryKind::Folder), ("lib", EntryKind::Submodule),]
    );
    let top = o.list("", from).await.unwrap();
    assert!(entries(&top).contains(&("vendor", EntryKind::Folder)));
    assert!(entries(&top).contains(&("lib", EntryKind::Link)));
    for path in ["vendor/lib", "vendor/lib/deep", "lib"] {
        let (why, said) = code(o.list(path, from).await);
        assert_eq!(why, ErrorCode::NotFound, "{path}");
        assert!(said.contains("submodule"), "{said}");
    }
    o.finish().await;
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
