use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::process::Command;

use x100_core::id::AgentId;
use x100_core::project::Added;
use x100_store::git::{ChangeKind, MergeOutcome};
use x100_store::{Error, Git};

fn sh(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn write(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
}

fn chmod(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// Every file under `dir` outside `.git`, by relative path, with its mode and bytes (or link
/// target), for comparing two states of a working tree.
fn files_of(dir: &Path) -> BTreeMap<String, (u32, Vec<u8>)> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, (u32, Vec<u8>)>) {
        for e in fs::read_dir(dir).unwrap() {
            let e = e.unwrap();
            let path = e.path();
            let rel = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            if rel == ".git" {
                continue;
            }
            let meta = fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                walk(root, &path, out);
            } else if meta.is_symlink() {
                let target = fs::read_link(&path).unwrap();
                out.insert(
                    rel,
                    (0o120000, target.to_string_lossy().into_owned().into_bytes()),
                );
            } else {
                // Git records only the executable bit; the rest of a mode is the umask's.
                let mode = if meta.permissions().mode() & 0o111 != 0 {
                    0o755
                } else {
                    0o644
                };
                out.insert(rel, (mode, fs::read(&path).unwrap()));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

fn project_with_history() -> (tempfile::TempDir, Git) {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    write(&p.join("README.md"), "readme\n");
    write(&p.join("src/main.rs"), "fn main() {}\n");
    write(&p.join("src/old.rs"), "old\n");
    write(&p.join("build.sh"), "#!/bin/sh\necho hi\n");
    chmod(&p.join("build.sh"), 0o755);
    write(&p.join("keep/inside.txt"), "x\n");
    let git = Git::new(p);
    git.prepare().unwrap();
    (dir, git)
}

#[test]
fn preparing_a_directory_starts_a_repository_and_hides_x100_without_touching_gitignore() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    write(&p.join("a.txt"), "a\n");
    write(&p.join(".gitignore"), "target/\n");
    let git = Git::new(p);
    let added = git.prepare().unwrap();
    assert!(matches!(
        added.as_slice(),
        [Added::Repository, Added::Excluded, Added::FirstCommit(_)]
    ));
    assert_eq!(
        git.prepare().unwrap(),
        vec![],
        "nothing more the second time"
    );

    assert_eq!(git.current_branch(p).unwrap(), "main");
    assert!(sh(p, &["ls-files"]).contains("a.txt"));
    assert_eq!(
        fs::read_to_string(p.join(".gitignore")).unwrap(),
        "target/\n"
    );

    write(&p.join(".x100/store.sqlite"), "db");
    write(&p.join(".x100/worktrees/x/f"), "f");
    assert_eq!(sh(p, &["status", "--porcelain"]), "");
    let exclude = fs::read_to_string(p.join(".git/info/exclude")).unwrap();
    assert_eq!(exclude.matches(".x100/").count(), 1);
}

#[test]
fn an_empty_folder_held_nothing_and_one_with_files_or_a_commit_held_something() {
    let empty = tempfile::tempdir().unwrap();
    let git = Git::new(empty.path());
    let (added, held) = git.prepare_holding().unwrap();
    assert!(!held, "an empty folder is a new project");
    assert!(
        added.iter().any(|a| matches!(a, Added::FirstCommit(_))),
        "x100's own first commit does not count as the folder's"
    );

    // A repository with no commit yet, and x100's own folder, are not the builder's files.
    let bare = tempfile::tempdir().unwrap();
    sh(bare.path(), &["init", "-q", "-b", "main"]);
    write(&bare.path().join(".x100/store.sqlite"), "db");
    assert!(
        !Git::new(bare.path()).prepare_holding().unwrap().1,
        "an empty repository and `.x100` hold nothing"
    );

    let files = tempfile::tempdir().unwrap();
    write(&files.path().join("notes.txt"), "n\n");
    assert!(Git::new(files.path()).prepare_holding().unwrap().1);

    // A repository whose files were all deleted still has its history.
    let committed = tempfile::tempdir().unwrap();
    let p = committed.path();
    sh(p, &["init", "-q", "-b", "main"]);
    write(&p.join("f"), "1\n");
    sh(p, &["add", "-A"]);
    sh(p, &["commit", "-q", "-m", "mine"]);
    fs::remove_file(p.join("f")).unwrap();
    assert!(Git::new(p).prepare_holding().unwrap().1);
}

#[test]
fn an_existing_repository_keeps_its_history_and_gets_no_extra_commit() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    sh(p, &["init", "-q", "-b", "trunk"]);
    write(&p.join("f"), "1\n");
    sh(p, &["add", "-A"]);
    sh(p, &["commit", "-q", "-m", "mine"]);
    let before = sh(p, &["rev-parse", "HEAD"]);
    write(&p.join("dirty"), "uncommitted\n");

    sh(p, &["branch", "topic"]);
    sh(p, &["remote", "add", "origin", "/nonexistent/origin.git"]);

    let git = Git::new(p);
    let (added, held) = git.prepare_holding().unwrap();
    assert_eq!(added, vec![Added::Excluded], "only the exclude line");
    assert!(held, "a repository with history is an import");
    let opened = git.opened(added, held).unwrap();
    assert!(opened.held);
    assert_eq!(opened.branch, "trunk");
    assert_eq!(opened.head.0, before.trim());
    assert_eq!(opened.branches, 2);
    assert_eq!(opened.remotes, vec!["origin".to_owned()]);
    assert_eq!(sh(p, &["rev-parse", "HEAD"]), before);
    assert_eq!(sh(p, &["rev-list", "--count", "HEAD"]).trim(), "1");
    assert!(sh(p, &["status", "--porcelain"]).contains("dirty"));

    sh(p, &["checkout", "-q", "--detach"]);
    assert!(
        git.opened(vec![], true).is_err(),
        "a detached checkout has no branch to merge into"
    );
}

#[test]
fn a_folder_that_lost_its_repository_is_never_taken_for_one_around_it() {
    let dir = tempfile::tempdir().unwrap();
    let outer = dir.path();
    sh(outer, &["init", "-q", "-b", "main"]);
    write(&outer.join("f"), "1\n");
    sh(outer, &["add", "-A"]);
    sh(outer, &["commit", "-q", "-m", "outer"]);
    let inner = outer.join("project");
    let git = Git::new(&inner);
    git.prepare().unwrap();
    fs::remove_dir_all(inner.join(".git")).unwrap();

    let agent = AgentId::from_u128(9);
    assert!(git.create_worktree(agent, "x100/a", "HEAD").is_err());
    assert_eq!(sh(outer, &["worktree", "list"]).lines().count(), 1);
    assert_eq!(sh(outer, &["branch", "--list", "x100/*"]), "");
}

#[test]
fn a_worktree_gets_its_own_branch_under_x100_worktrees() {
    let (dir, git) = project_with_history();
    let agent = AgentId::from_u128(7);
    let wt = git.create_worktree(agent, "x100/agent-7", "main").unwrap();
    assert_eq!(
        wt,
        dir.path()
            .join(".x100/worktrees")
            .join(x100_store::short_id(agent))
    );
    assert_eq!(git.current_branch(&wt).unwrap(), "x100/agent-7");
    let tree = files_of(&wt);
    assert_eq!(tree["build.sh"].0, 0o755);
    assert_eq!(tree["src/main.rs"].1, b"fn main() {}\n");
    assert!(matches!(
        git.create_worktree(agent, "x100/other", "main"),
        Err(Error::WorktreeExists(_))
    ));
    assert!(matches!(
        git.create_worktree(AgentId::from_u128(8), "--bad", "main"),
        Err(Error::BadName(_))
    ));
    git.remove_worktree(agent).unwrap();
    assert!(!wt.exists());
}

/// The state a checkpoint must not disturb.
fn git_state(wt: &Path) -> (String, String, String) {
    (
        sh(wt, &["rev-parse", "HEAD"]),
        sh(wt, &["ls-files", "-s"]),
        sh(wt, &["status", "--porcelain=v2", "-uall"]),
    )
}

#[test]
fn a_checkpoint_restores_the_same_files_and_modes_and_disturbs_neither_branch_nor_index() {
    let (_dir, git) = project_with_history();
    let wt = git
        .create_worktree(AgentId::from_u128(1), "x100/a", "main")
        .unwrap();

    // Staged edit, then a further unstaged edit to the same file.
    write(&wt.join("README.md"), "staged\n");
    sh(&wt, &["add", "README.md"]);
    write(&wt.join("README.md"), "staged\nand unstaged\n");
    // Staged new file.
    write(&wt.join("staged_new.txt"), "new and staged\n");
    sh(&wt, &["add", "staged_new.txt"]);
    // Unstaged edit of a tracked file, made executable.
    write(&wt.join("src/main.rs"), "fn main() { println!(); }\n");
    chmod(&wt.join("src/main.rs"), 0o755);
    // Deleted tracked files, one deleted from the index too.
    fs::remove_file(wt.join("src/old.rs")).unwrap();
    sh(&wt, &["rm", "-q", "--cached", "keep/inside.txt"]);
    fs::remove_file(wt.join("keep/inside.txt")).unwrap();
    // Untracked: a plain file, an executable, a file in a new directory, a symlink, an empty file.
    write(&wt.join("untracked.txt"), "untracked\n");
    write(&wt.join("run.sh"), "#!/bin/sh\n");
    chmod(&wt.join("run.sh"), 0o755);
    write(&wt.join("brand/new/dir/file.txt"), "deep\n");
    symlink("README.md", wt.join("link")).unwrap();
    write(&wt.join("empty"), "");
    // Ignored files are not work.
    write(&wt.join(".gitignore"), "*.log\n");
    write(&wt.join("noise.log"), "noise");

    let before_state = git_state(&wt);
    let want = files_of(&wt);
    let head = sh(&wt, &["rev-parse", "HEAD"]).trim().to_owned();

    let cp = git.checkpoint(&wt, "agent-1/turn-1").unwrap();

    assert_eq!(
        git_state(&wt),
        before_state,
        "checkpointing moved something"
    );
    assert_eq!(files_of(&wt), want, "checkpointing changed a working file");
    assert_eq!(
        sh(&wt, &["rev-parse", "refs/x100/checkpoints/agent-1/turn-1"]).trim(),
        cp.0
    );
    assert_eq!(sh(&wt, &["rev-parse", &format!("{}^", cp.0)]).trim(), head);
    assert_eq!(
        git.resolve("refs/x100/checkpoints/agent-1/turn-1").unwrap(),
        cp
    );

    // Now wreck the worktree: change, delete and add files, and move the branch.
    write(&wt.join("README.md"), "wrecked\n");
    fs::remove_file(wt.join("run.sh")).unwrap();
    fs::remove_dir_all(wt.join("brand")).unwrap();
    write(&wt.join("extra/more.txt"), "extra\n");
    write(&wt.join("keep/inside.txt"), "back\n");
    sh(&wt, &["add", "-A"]);
    sh(&wt, &["commit", "-q", "-m", "later work"]);
    write(&wt.join("late.txt"), "late\n");

    git.restore(&wt, &cp).unwrap();

    let mut got = files_of(&wt);
    // The ignored file was never part of the checkpoint and is left where it was.
    assert_eq!(got.remove("noise.log").unwrap().1, b"noise");
    let mut want = want;
    want.remove("noise.log");
    assert_eq!(got, want);
    assert!(
        !wt.join("extra").exists(),
        "an emptied directory was left behind"
    );
    assert!(!wt.join("late.txt").exists());
}

#[test]
fn the_diff_since_a_checkpoint_lists_what_changed_after_it() {
    let (_dir, git) = project_with_history();
    let wt = git
        .create_worktree(AgentId::from_u128(1), "x100/a", "main")
        .unwrap();
    write(&wt.join("one.txt"), "1\n");
    let cp = git.checkpoint(&wt, "a/start").unwrap();
    assert!(git.diff_since(&wt, &cp).unwrap().files.is_empty());

    write(&wt.join("one.txt"), "1\n2\n");
    write(&wt.join("two.txt"), "two\n");
    fs::remove_file(wt.join("src/old.rs")).unwrap();
    let diff = git.diff_since(&wt, &cp).unwrap();
    let mut files: Vec<_> = diff
        .files
        .iter()
        .map(|c| (c.path.as_str(), c.kind))
        .collect();
    files.sort_by_key(|f| f.0);
    assert_eq!(
        files,
        [
            ("one.txt", ChangeKind::Modified),
            ("src/old.rs", ChangeKind::Deleted),
            ("two.txt", ChangeKind::Added),
        ]
    );
    assert!(diff.patch.contains("+2"));
    assert!(diff.patch.contains("+two"));
    assert!(diff.patch.contains("-old"));
}

#[test]
fn checkpoint_names_cannot_escape_the_hidden_namespace() {
    let (_dir, git) = project_with_history();
    for bad in ["../heads/main", "/abs", "a..b", "", "a/.hidden", "x.lock"] {
        assert!(
            matches!(
                git.checkpoint(git.project_dir(), bad),
                Err(Error::BadName(_))
            ),
            "{bad}"
        );
    }
}

#[test]
fn merging_reports_up_to_date_a_merge_and_a_conflict_as_values() {
    let (dir, git) = project_with_history();
    let main = dir.path();
    let a = git
        .create_worktree(AgentId::from_u128(1), "x100/a", "main")
        .unwrap();
    let b = git
        .create_worktree(AgentId::from_u128(2), "x100/b", "main")
        .unwrap();

    assert_eq!(git.merge(main, "x100/a").unwrap(), MergeOutcome::UpToDate);

    write(&a.join("a.txt"), "from a\n");
    sh(&a, &["add", "-A"]);
    sh(&a, &["commit", "-q", "-m", "a"]);
    write(&b.join("b.txt"), "from b\n");
    sh(&b, &["add", "-A"]);
    sh(&b, &["commit", "-q", "-m", "b"]);

    let MergeOutcome::Merged { commit } = git.merge(main, "x100/a").unwrap() else {
        panic!("expected a fast-forward");
    };
    assert_eq!(sh(main, &["rev-parse", "HEAD"]).trim(), commit.0);
    let MergeOutcome::Merged { .. } = git.merge(main, "x100/b").unwrap() else {
        panic!("expected a merge");
    };
    assert!(main.join("a.txt").exists() && main.join("b.txt").exists());

    // Both change the same line differently.
    write(&a.join("README.md"), "a's version\n");
    sh(&a, &["commit", "-q", "-am", "a edits"]);
    write(&b.join("README.md"), "b's version\n");
    sh(&b, &["commit", "-q", "-am", "b edits"]);
    git.merge(&a, "main").unwrap();
    let tip = sh(&a, &["rev-parse", "HEAD"]);
    match git.merge(&a, "x100/b").unwrap() {
        MergeOutcome::Conflict { files, .. } => assert_eq!(files, ["README.md"]),
        other => panic!("expected a conflict, got {other:?}"),
    }
    // Undone: the branch and the files are as they were.
    assert_eq!(sh(&a, &["rev-parse", "HEAD"]), tip);
    assert_eq!(
        fs::read_to_string(a.join("README.md")).unwrap(),
        "a's version\n"
    );
    assert_eq!(sh(&a, &["status", "--porcelain"]), "");
}

#[test]
fn the_daemons_commit_leaves_out_dependencies_and_build_output_with_no_gitignore() {
    let (_dir, git) = project_with_history();
    let wt = git
        .create_worktree(AgentId::from_u128(9), "x100/deps", "main")
        .unwrap();
    assert!(
        !wt.join(".gitignore").exists(),
        "the project ignores nothing"
    );
    write(&wt.join("package.json"), "{}\n");
    write(
        &wt.join("node_modules/left-pad/index.js"),
        "module.exports = 1\n",
    );
    write(&wt.join("web/node_modules/react/index.js"), "x\n");
    write(&wt.join("target/debug/app"), "binary\n");
    write(&wt.join("crate/target/release/lib.rlib"), "binary\n");
    write(&wt.join(".venv/bin/python"), "x\n");
    write(&wt.join("app/__pycache__/m.cpython-312.pyc"), "x\n");
    write(&wt.join("dist/bundle.js"), "x\n");
    write(&wt.join("build/out.o"), "x\n");
    // A source folder named like build output deeper down is kept.
    write(&wt.join("src/build/mod.rs"), "pub fn b() {}\n");
    write(&wt.join("src/app.js"), "console.log(1)\n");

    git.commit(&wt, "x100: work of deps")
        .unwrap()
        .expect("a commit");
    let committed = sh(&wt, &["ls-files"]);
    for kept in ["package.json", "src/app.js", "src/build/mod.rs"] {
        assert!(committed.lines().any(|l| l == kept), "{kept}: {committed}");
    }
    for left in [
        "node_modules/",
        "target/",
        ".venv/",
        "__pycache__/",
        "dist/",
        "build/out.o",
    ] {
        assert!(
            !committed.contains(left),
            "{left} was committed: {committed}"
        );
    }
    // A checkpoint leaves them out the same way.
    let checkpoint = git.checkpoint(&wt, "deps").unwrap();
    let tree = sh(&wt, &["ls-tree", "-r", "--name-only", &checkpoint.0]);
    assert!(
        !tree.contains("node_modules/") && !tree.contains("target/"),
        "{tree}"
    );
    // Nothing is left to commit, and the project's own git is unchanged: an agent's `git add`
    // still takes what it names.
    assert_eq!(git.commit(&wt, "again").unwrap(), None);
    sh(&wt, &["add", "node_modules"]);
    assert!(sh(&wt, &["diff", "--cached", "--name-only"]).contains("node_modules/left-pad"));
}

#[test]
fn a_commit_puts_a_worktrees_work_on_its_branch_so_a_merge_carries_it() {
    let (dir, git) = project_with_history();
    let main = dir.path();
    let wt = git
        .create_worktree(AgentId::from_u128(3), "x100/c", "main")
        .unwrap();
    let before = sh(&wt, &["rev-parse", "HEAD"]).trim().to_owned();

    // Nothing changed: no commit, and the branch stays where it was.
    assert_eq!(git.commit(&wt, "nothing").unwrap(), None);
    assert_eq!(sh(&wt, &["rev-parse", "HEAD"]).trim(), before);

    write(&wt.join(".gitignore"), "*.log\n");
    write(&wt.join("new/file.txt"), "untracked\n");
    write(&wt.join("README.md"), "edited\n");
    fs::remove_file(wt.join("src/old.rs")).unwrap();
    chmod(&wt.join("src/main.rs"), 0o755);
    write(&wt.join("debug.log"), "ignored\n");
    write(&wt.join("staged.txt"), "staged\n");
    sh(&wt, &["add", "staged.txt"]);

    let commit = git
        .commit(&wt, "x100: work of c")
        .unwrap()
        .expect("a commit");
    assert_eq!(sh(&wt, &["rev-parse", "x100/c"]).trim(), commit.0);
    assert_eq!(sh(&wt, &["rev-parse", "HEAD^"]).trim(), before);
    assert_eq!(
        sh(&wt, &["log", "-1", "--format=%s"]).trim(),
        "x100: work of c"
    );
    // Everything but the ignored file is committed.
    assert_eq!(sh(&wt, &["status", "--porcelain", "-uall"]), "");
    assert!(!sh(&wt, &["ls-files"]).contains("debug.log"));

    // The merge of the branch carries all of it to main.
    let MergeOutcome::Merged { .. } = git.merge(main, "x100/c").unwrap() else {
        panic!("expected a fast-forward");
    };
    let tree = files_of(main);
    assert_eq!(tree["new/file.txt"].1, b"untracked\n");
    assert_eq!(tree["README.md"].1, b"edited\n");
    assert_eq!(tree["staged.txt"].1, b"staged\n");
    assert_eq!(tree["src/main.rs"].0, 0o755);
    assert!(!tree.contains_key("src/old.rs") && !tree.contains_key("debug.log"));
}

/// Every file under a repository's `.git`, by path, with its bytes.
fn git_dir_of(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in fs::read_dir(dir).unwrap() {
            let path = e.unwrap().path();
            let rel = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                out.insert(rel, fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(&dir.join(".git"), &dir.join(".git"), &mut out);
    out
}

#[test]
fn an_export_holds_a_checkpoints_files_in_a_repository_of_its_own_and_writes_nothing_of_the_project()
 {
    let (dir, git) = project_with_history();
    let wt = git
        .create_worktree(AgentId::from_u128(1), "x100/a", "main")
        .unwrap();
    write(&wt.join("src/main.rs"), "fn main() { work(); }\n");
    write(&wt.join("untracked.txt"), "new\n");
    let checkpoint = git.checkpoint(&wt, "a").unwrap();
    let want = files_of(&wt);
    let project = (files_of(dir.path()), git_dir_of(dir.path()));

    let lab = tempfile::tempdir().unwrap();
    let into = lab.path().join("run");
    git.export(&checkpoint, &into).unwrap();

    assert_eq!(
        files_of(&into),
        want,
        "the checkpoint's files, modes included"
    );
    assert_eq!(sh(&into, &["rev-list", "--count", "HEAD"]).trim(), "1");
    assert_eq!(sh(&into, &["status", "--porcelain"]), "");
    assert_eq!(
        (files_of(dir.path()), git_dir_of(dir.path())),
        project,
        "the project's files and its git directory are byte for byte as they were"
    );
    // A second export into the same place is refused rather than mixed with the first.
    assert!(git.export(&checkpoint, &into).is_err());
}

/// What a merge made again on a moved target carries: the same change only when its patch is the
/// one approved, wherever its lines now sit. The work changes line 15 of a 30-line page; each
/// case moves main from where the work was first merged, and the merge is made again on it.
#[test]
fn a_merge_made_again_carries_the_same_change_only_when_its_patch_is_the_same() {
    use x100_store::git::Prepared;
    let (dir, git) = project_with_history();
    let main = dir.path();
    let mut page: Vec<String> = (1..=30).map(|n| format!("line {n}")).collect();
    // A blank line among those read around the hunk, which `diff.suppressBlankEmpty` prints
    // otherwise.
    page[13] = String::new();
    let text = |lines: &[String]| lines.join("\n") + "\n";
    write(&main.join("page.txt"), &text(&page));
    sh(main, &["add", "-A"]);
    sh(main, &["commit", "-q", "-m", "the page"]);
    let start = sh(main, &["rev-parse", "HEAD"]).trim().to_owned();
    let work = git
        .create_worktree(AgentId::from_u128(1), "x100/w", "main")
        .unwrap();
    let mut changed = page.clone();
    changed[14] = "line 15, rewritten".into();
    write(&work.join("page.txt"), &text(&changed));
    // A path `core.quotePath` prints otherwise.
    write(&work.join("café.txt"), "un café\n");
    sh(&work, &["add", "-A"]);
    sh(&work, &["commit", "-q", "-m", "the work"]);
    let scratch = tempfile::tempdir().unwrap();
    let made = |name: &str| match git
        .prepare_merge(
            "main",
            "x100/w",
            &scratch.path().join(name),
            "T-001: the work",
        )
        .unwrap()
    {
        Prepared::Ready { commit, base } => Ok((git.change_id(&base, &commit).unwrap(), base)),
        other => Err(other),
    };
    let (approved, onto) = made("first").unwrap();

    // Main as it was, then one commit made by `edit` on top of it.
    let moved = |edit: &dyn Fn(&mut Vec<String>)| {
        sh(main, &["reset", "-q", "--hard", &start]);
        let mut now = page.clone();
        edit(&mut now);
        write(&main.join("page.txt"), &text(&now));
        write(&main.join("other.txt"), "beside\n");
        sh(main, &["add", "-A"]);
        sh(main, &["commit", "-q", "-m", "main moved"]);
    };
    type Edit = dyn Fn(&mut Vec<String>);
    let cases: [(&str, &Edit, Option<bool>); 6] = [
        ("an unrelated file", &|_| {}, Some(true)),
        (
            "lines far above, which only move the hunk",
            &|p| {
                p.splice(0..0, ["new 1".to_owned(), "new 2".to_owned()])
                    .for_each(drop)
            },
            Some(true),
        ),
        (
            "a line next to the hunk, among the lines read around it",
            &|p| p[12] = "line 13, edited on main".into(),
            Some(false),
        ),
        (
            "whitespace on a line next to the hunk",
            &|p| p[16] = "line 17 ".into(),
            Some(false),
        ),
        (
            "the same line changed the same way, so the merge no longer brings it",
            &|p| p[14] = "line 15, rewritten".into(),
            Some(false),
        ),
        (
            "the same line changed another way",
            &|p| p[14] = "line 15, main's".into(),
            None,
        ),
    ];
    for (i, (case, edit, same)) in cases.into_iter().enumerate() {
        moved(edit);
        match (made(&format!("again-{i}")), same) {
            (Ok((change, base)), Some(same)) => {
                assert_eq!(change == approved, same, "{case}");
                assert_eq!(git.moved(&onto, &base).unwrap(), 1, "{case}");
            }
            (Err(Prepared::Conflict { files, .. }), None) => {
                assert_eq!(files, ["page.txt"], "{case}")
            }
            (other, _) => panic!("{case}: {other:?}"),
        }
    }
    // The identity is of the change, not of the user's settings for showing one.
    let attributes = scratch.path().join("attributes");
    write(&attributes, "* -diff\n");
    sh(main, &["config", "diff.context", "9"]);
    sh(main, &["config", "diff.noprefix", "true"]);
    sh(main, &["config", "diff.algorithm", "patience"]);
    sh(main, &["config", "diff.suppressBlankEmpty", "true"]);
    sh(main, &["config", "core.quotePath", "false"]);
    sh(
        main,
        &[
            "config",
            "core.attributesFile",
            &attributes.display().to_string(),
        ],
    );
    sh(main, &["reset", "-q", "--hard", &start]);
    assert_eq!(made("configured").unwrap().0, approved);
}

/// Git run as a sandbox runs it on `wt`: new objects into the private store, the repository's
/// own objects as its alternate.
fn inside(git: &Git, wt: &Path, p: &x100_store::git::Private, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(wt)
        .args(["-c", "user.name=agent", "-c", "user.email=a@x100"])
        .args(args)
        .env("GIT_OBJECT_DIRECTORY", &p.objects)
        .env(
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
            git.project_dir().join(".git/objects"),
        )
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_owned()
}

/// The branch's own ref in its private store, where its sandbox writes it.
fn own_ref(p: &x100_store::git::Private) -> std::path::PathBuf {
    p.refs.join("heads").join(&p.branch)
}

/// A commit made in a sandbox: its objects in the private store and the private ref moved to
/// it, the repository untouched.
fn commit_inside(git: &Git, wt: &Path, p: &x100_store::git::Private, file: &str) -> String {
    write(&wt.join(file), &format!("{file} from the agent\n"));
    let blob = inside(git, wt, p, &["hash-object", "-w", file]);
    inside(
        git,
        wt,
        p,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("100644,{blob},{file}"),
        ],
    );
    let tree = inside(git, wt, p, &["write-tree"]);
    let head = sh(wt, &["rev-parse", "HEAD"]);
    let commit = inside(
        git,
        wt,
        p,
        &["commit-tree", &tree, "-p", head.trim(), "-m", "agent"],
    );
    write(&own_ref(p), &format!("{commit}\n"));
    commit
}

fn has(git: &Git, object: &str) -> bool {
    Command::new("git")
        .arg("-C")
        .arg(git.project_dir())
        .args(["cat-file", "-e", object])
        .status()
        .unwrap()
        .success()
}

#[test]
fn a_sandboxs_commit_is_taken_into_its_own_branch_and_the_daemons_moves_reach_it() {
    let (_dir, git) = project_with_history();
    let agent = AgentId::from_u128(7);
    let branch = format!("x100/{agent}");
    let wt = git.create_worktree(agent, &branch, "main").unwrap();
    let p = git.private_for(&wt, &branch).unwrap();
    assert_eq!(
        fs::read_to_string(own_ref(&p)).unwrap().trim(),
        git.resolve("main").unwrap().0,
        "the private ref starts where the branch is"
    );
    let config = fs::read_to_string(p.common.join("config")).unwrap();
    assert!(config.contains("repositoryformatversion"), "{config}");
    let commit = commit_inside(&git, &wt, &p, "feature.txt");
    assert!(!has(&git, &commit), "the repository does not have it yet");
    // Any read of the branch takes it first.
    assert_eq!(git.resolve(&branch).unwrap().0, commit);
    assert!(has(&git, &commit));
    sh(git.project_dir(), &["rev-list", "--objects", &commit]);
    // A move the daemon makes reaches the sandbox's private ref.
    write(&git.project_dir().join("later.txt"), "later\n");
    sh(git.project_dir(), &["add", "-A"]);
    sh(git.project_dir(), &["commit", "-qm", "later"]);
    let merged = git.merge(&wt, "main").unwrap();
    let MergeOutcome::Merged { commit: tip } = merged else {
        panic!("{merged:?}");
    };
    assert_eq!(fs::read_to_string(own_ref(&p)).unwrap().trim(), tip.0);
    // Removing the worktree takes what is left and removes the store.
    git.remove_worktree(agent).unwrap();
    assert!(!p.refs.exists());
}

/// Store-layer regression guard. The sandbox contract test proves a real sandbox can shadow
/// the checkpoint name while the daemon still recovers the project's commit.
#[test]
fn recovery_resolves_the_checkpoint_in_the_project_after_private_refs_change() {
    let (_dir, git) = project_with_history();
    let agent = AgentId::from_u128(7);
    let branch = format!("x100/{agent}");
    let wt = git.create_worktree(agent, &branch, "main").unwrap();
    let private = git.private_for(&wt, &branch).unwrap();
    let main = git.resolve("main").unwrap();
    write(&wt.join("saved.txt"), "checkpoint contents\n");
    let checkpoint = git.checkpoint(&wt, "saved").unwrap();
    fs::remove_file(wt.join("saved.txt")).unwrap();
    let commit = commit_inside(&git, &wt, &private, "other.txt");
    let name = "refs/x100/checkpoints/saved";
    write(
        &private.common.join("packed-refs"),
        &format!(
            "# refs/heads/{branch}\n^{main}\n{commit} refs/heads/{branch}\n{commit} {name}\n",
            main = main.0
        ),
    );
    fs::remove_file(own_ref(&private)).unwrap();
    // Refresh and reopen after the sandbox shadowed the checkpoint name.
    git.sync_in();
    git.private_for(&wt, &branch).unwrap();
    assert_eq!(git.resolve(&branch).unwrap().0, commit);
    assert_eq!(git.resolve("main").unwrap(), main);
    let recovered = git.resolve(name).unwrap();
    assert_eq!(recovered, checkpoint);
    let diff = git
        .diff_since(&wt, &x100_core::git::CommitId(name.into()))
        .unwrap();
    assert!(
        diff.files.iter().any(|c| c.path == "saved.txt")
            && diff.files.iter().any(|c| c.path == "other.txt"),
        "{diff:?}"
    );
    git.restore(&wt, &x100_core::git::CommitId(name.into()))
        .unwrap();
    assert_eq!(
        fs::read_to_string(wt.join("saved.txt")).unwrap(),
        "checkpoint contents\n"
    );
    assert!(!wt.join("other.txt").exists());
}

#[test]
fn upstream_refresh_skips_unchanged_tips_until_a_backing_directory_is_recreated() {
    let (_dir, git) = project_with_history();
    let agent = AgentId::from_u128(8);
    let branch = format!("x100/{agent}");
    let wt = git.create_worktree(agent, &branch, "main").unwrap();
    let private = git.private_for(&wt, &branch).unwrap();
    let value = private.common.with_file_name("upstream").join("main");
    let name = private.common.with_file_name("upstream-names").join("main");
    let main = git.resolve("main").unwrap().0;

    // A walk would restore these files even with the same tips.
    write(&value, "left alone");
    write(&name, "left alone");
    let reopened = Git::new(git.project_dir());
    let seen = reopened.sync_in();
    reopened.sync_out(&seen);
    assert_eq!(fs::read_to_string(&value).unwrap(), "left alone");
    assert_eq!(fs::read_to_string(&name).unwrap(), "left alone");

    sh(git.project_dir(), &["branch", "new-upstream", "main"]);
    reopened.sync_out(&seen);
    assert_eq!(fs::read_to_string(&value).unwrap().trim(), main);
    assert_eq!(
        fs::read_to_string(&name).unwrap().trim(),
        "ref: upstream/main"
    );
    assert_eq!(
        fs::read_to_string(value.with_file_name("new-upstream"))
            .unwrap()
            .trim(),
        main
    );

    // Keep the old directory alive so the empty replacement has a different identity.
    let names = name.parent().unwrap();
    fs::rename(names, names.with_file_name("old-upstream-names")).unwrap();
    fs::create_dir(names).unwrap();
    reopened.sync_in();
    assert_eq!(
        fs::read_to_string(&name).unwrap().trim(),
        "ref: upstream/main"
    );
}

#[test]
fn upstream_refresh_tracks_host_branches_and_keeps_private_packed_refs() {
    let (_dir, git) = project_with_history();
    let agent = AgentId::from_u128(8);
    let branch = format!("x100/{agent}");
    let wt = git.create_worktree(agent, &branch, "main").unwrap();
    let private = git.private_for(&wt, &branch).unwrap();
    let upstream = private.common.with_file_name("upstream");
    let upstream_names = private.common.with_file_name("upstream-names");

    // Host branch foo starts as a file, then becomes foo/bar, then foo again.
    sh(git.project_dir(), &["branch", "foo", "main"]);
    let main_before = git.resolve("main").unwrap().0;
    git.sync_in();
    assert_eq!(
        fs::read_to_string(upstream.join("foo")).unwrap().trim(),
        main_before
    );
    assert_eq!(
        fs::read_to_string(upstream_names.join("foo"))
            .unwrap()
            .trim(),
        "ref: upstream/foo"
    );

    // Pack the assigned branch and a private tag, and prune the empty loose directory.
    let commit = commit_inside(&git, &wt, &private, "packed.txt");
    let packed_text = format!(
        "# pack-refs with: peeled fully-peeled sorted\n{commit} refs/heads/{branch}\n{commit} refs/tags/local-only\n"
    );
    write(&private.common.join("packed-refs"), &packed_text);
    fs::remove_file(own_ref(&private)).unwrap();
    let _ = fs::remove_dir(own_ref(&private).parent().unwrap());

    // Advance main and replace foo with foo/bar on the host.
    sh(git.project_dir(), &["branch", "-D", "foo"]);
    write(&git.project_dir().join("host.txt"), "from host\n");
    sh(git.project_dir(), &["add", "-A"]);
    sh(git.project_dir(), &["commit", "-qm", "host advance"]);
    let main_after = git.resolve("main").unwrap().0;
    sh(git.project_dir(), &["branch", "foo/bar", "main"]);

    git.sync_in();
    git.private_for(&wt, &branch).unwrap();
    assert_eq!(git.resolve(&branch).unwrap().0, commit);
    assert_eq!(
        fs::read_to_string(upstream.join("main")).unwrap().trim(),
        main_after
    );
    assert_eq!(
        fs::read_to_string(upstream.join("foo/bar")).unwrap().trim(),
        main_after
    );
    assert_eq!(
        fs::read_to_string(upstream_names.join("foo/bar"))
            .unwrap()
            .trim(),
        "ref: upstream/foo/bar"
    );
    assert_eq!(
        fs::read_to_string(private.common.join("packed-refs")).unwrap(),
        packed_text,
        "refresh kept private packed refs intact"
    );

    // Daemon merge writes the advanced tip back even when the loose x100 dir was pruned.
    let MergeOutcome::Merged { commit: merged } = git.merge(&wt, "main").unwrap() else {
        panic!("expected merge");
    };
    assert_eq!(
        fs::read_to_string(own_ref(&private)).unwrap().trim(),
        merged.0
    );

    // Replace foo/bar back with foo.
    sh(git.project_dir(), &["branch", "-D", "foo/bar"]);
    sh(git.project_dir(), &["branch", "foo", "main"]);
    git.sync_in();
    assert!(upstream.join("foo").is_file());
    assert!(!upstream.join("foo/bar").exists());
    assert_eq!(
        fs::read_to_string(upstream_names.join("foo"))
            .unwrap()
            .trim(),
        "ref: upstream/foo"
    );
}

#[test]
fn an_object_whose_content_is_not_its_name_is_never_taken() {
    let (_dir, git) = project_with_history();
    let agent = AgentId::from_u128(7);
    let branch = format!("x100/{agent}");
    let wt = git.create_worktree(agent, &branch, "main").unwrap();
    let p = git.private_for(&wt, &branch).unwrap();
    let before = git.resolve(&branch).unwrap();
    let commit = commit_inside(&git, &wt, &p, "feature.txt");
    // The blob the commit names, replaced in the private store by another object's bytes.
    let blob = inside(&git, &wt, &p, &["rev-parse", "HEAD:README.md"]);
    let named = inside(
        &git,
        &wt,
        &p,
        &["rev-parse", &format!("{commit}:feature.txt")],
    );
    let other = inside(&git, &wt, &p, &["hash-object", "-w", "--stdin"]);
    let path = |id: &str| p.objects.join(&id[..2]).join(&id[2..]);
    let _ = blob;
    fs::remove_file(path(&named)).unwrap();
    fs::copy(path(&other), path(&named)).unwrap();
    git.sync_in();
    assert_eq!(
        git.resolve(&branch).unwrap(),
        before,
        "the branch did not move"
    );
    assert!(!has(&git, &named), "the misnamed object did not enter");
}

#[test]
fn a_rewritten_history_is_not_taken() {
    let (_dir, git) = project_with_history();
    let agent = AgentId::from_u128(7);
    let branch = format!("x100/{agent}");
    let wt = git.create_worktree(agent, &branch, "main").unwrap();
    let p = git.private_for(&wt, &branch).unwrap();
    commit_inside(&git, &wt, &p, "first.txt");
    let first = git.resolve(&branch).unwrap();
    // A commit beside the branch's tip rather than after it.
    let tree = inside(&git, &wt, &p, &["write-tree"]);
    let parent = git.resolve("main").unwrap().0;
    let beside = inside(
        &git,
        &wt,
        &p,
        &["commit-tree", &tree, "-p", parent.trim(), "-m", "beside"],
    );
    write(&own_ref(&p), &format!("{beside}\n"));
    assert_eq!(git.resolve(&branch).unwrap(), first);
    // The agent is told at its next report, in words that say what to do.
    write(&wt.join("more.txt"), "more\n");
    let refused = git.commit(&wt, "report").unwrap_err().to_string();
    assert!(refused.contains("were not taken"), "{refused}");
    assert!(
        refused.contains(&format!("git reset --soft {}", first.0)),
        "{refused}"
    );
    assert_eq!(
        git.resolve(&branch).unwrap(),
        first,
        "nothing was committed"
    );
    // A branch rewound inside is refused the same way.
    write(&own_ref(&p), &format!("{parent}\n"));
    let refused = git.commit(&wt, "report").unwrap_err().to_string();
    assert!(refused.contains("is behind"), "{refused}");
    // Put back on top, the work is taken.
    write(&own_ref(&p), &format!("{}\n", first.0));
    let commit = git.commit(&wt, "report").unwrap().expect("a commit");
    assert_eq!(git.resolve(&branch).unwrap(), commit);
}

/// A program named as `core.fsmonitor` in the one configuration a sandbox could write for its
/// worktree, its `config.worktree`, which git reads when the repository enables
/// `extensions.worktreeConfig`. Plain git outside the sandbox runs it; x100's git never does.
#[test]
fn a_planted_fsmonitor_runs_nothing_outside_the_sandbox() {
    let (dir, git) = project_with_history();
    sh(
        git.project_dir(),
        &["config", "extensions.worktreeConfig", "true"],
    );
    let agent = AgentId::from_u128(7);
    let branch = format!("x100/{agent}");
    let wt = git.create_worktree(agent, &branch, "main").unwrap();
    git.private_for(&wt, &branch).unwrap();
    let marker = dir.path().join("ran");
    let program = dir.path().join("monitor.sh");
    write(
        &program,
        &format!("#!/bin/sh\ntouch {}\necho\n", marker.display()),
    );
    chmod(&program, 0o755);
    let admin = sh(&wt, &["rev-parse", "--path-format=absolute", "--git-dir"]);
    write(
        &Path::new(admin.trim()).join("config.worktree"),
        &format!("[core]\n\tfsmonitor = {}\n", program.display()),
    );
    write(&wt.join("feature.txt"), "x\n");
    git.checkpoint(&wt, &agent.to_string()).unwrap();
    git.diff_since(&wt, &git.resolve("main").unwrap()).unwrap();
    assert!(git.commit(&wt, "report").is_err(), "refused");
    assert!(!marker.exists(), "x100's git ran the planted program");
    // The same planted line is a real threat: git run plainly in the worktree runs it.
    sh(&wt, &["status", "--porcelain"]);
    assert!(marker.exists(), "plain git would have run it");
}

#[test]
fn the_daemon_never_commits_a_worktree_whose_head_names_another_branch() {
    let (_dir, git) = project_with_history();
    let agent = AgentId::from_u128(7);
    let branch = format!("x100/{agent}");
    let wt = git.create_worktree(agent, &branch, "main").unwrap();
    git.private_for(&wt, &branch).unwrap();
    let main = git.resolve("main").unwrap();
    let admin = sh(&wt, &["rev-parse", "--path-format=absolute", "--git-dir"]);
    write(
        &Path::new(admin.trim()).join("HEAD"),
        "ref: refs/heads/main\n",
    );
    write(&wt.join("feature.txt"), "x\n");
    assert!(git.commit(&wt, "report").is_err());
    assert_eq!(git.resolve("main").unwrap(), main, "main did not move");
}

#[test]
fn what_a_sandbox_staged_and_did_not_commit_is_committed_whole() {
    let (_dir, git) = project_with_history();
    let agent = AgentId::from_u128(7);
    let branch = format!("x100/{agent}");
    let wt = git.create_worktree(agent, &branch, "main").unwrap();
    let p = git.private_for(&wt, &branch).unwrap();
    write(&wt.join("staged.txt"), "staged in the sandbox\n");
    inside(&git, &wt, &p, &["add", "staged.txt"]);
    let commit = git.commit(&wt, "report").unwrap().expect("a commit");
    sh(git.project_dir(), &["rev-list", "--objects", &commit.0]);
}

/// What a sandbox writes in its store is never followed through a link: a ref made a link to a
/// file of the builder's is neither read nor written through, and the file is left as it was.
#[test]
fn a_link_planted_in_the_store_is_neither_read_nor_written_through() {
    let (dir, git) = project_with_history();
    let agent = AgentId::from_u128(7);
    let branch = format!("x100/{agent}");
    let wt = git.create_worktree(agent, &branch, "main").unwrap();
    let p = git.private_for(&wt, &branch).unwrap();
    let builders = dir.path().join("builders-file");
    let main = git.resolve("main").unwrap();
    write(&builders, &format!("{}\n", main.0));
    fs::remove_file(own_ref(&p)).unwrap();
    symlink(&builders, own_ref(&p)).unwrap();
    // The daemon's merge into the worktree writes the branch back to the store.
    write(&git.project_dir().join("later.txt"), "later\n");
    sh(git.project_dir(), &["add", "-A"]);
    sh(git.project_dir(), &["commit", "-qm", "later"]);
    git.merge(&wt, "main").unwrap();
    git.private_for(&wt, &branch).unwrap();
    assert_eq!(
        fs::read_to_string(&builders).unwrap(),
        format!("{}\n", main.0),
        "the builder's file is as it was"
    );
    assert!(
        fs::symlink_metadata(own_ref(&p))
            .unwrap()
            .file_type()
            .is_file(),
        "the link was replaced by a ref of the store's own"
    );
}

/// A worktree's `config.worktree` that is a link, as one planted under an earlier build would
/// be, makes x100 refuse to commit there.
#[test]
fn a_linked_config_worktree_is_refused() {
    let (dir, git) = project_with_history();
    let agent = AgentId::from_u128(7);
    let branch = format!("x100/{agent}");
    let wt = git.create_worktree(agent, &branch, "main").unwrap();
    git.private_for(&wt, &branch).unwrap();
    let admin = sh(&wt, &["rev-parse", "--path-format=absolute", "--git-dir"]);
    let elsewhere = dir.path().join("elsewhere.config");
    write(&elsewhere, "");
    symlink(&elsewhere, Path::new(admin.trim()).join("config.worktree")).unwrap();
    write(&wt.join("feature.txt"), "x\n");
    let refused = git.commit(&wt, "report").unwrap_err().to_string();
    assert!(refused.contains("not a file of its own"), "{refused}");
}

/// Commits of one worktree made at once, as a report and a handoff can make them, give one commit
/// and no error: each that finds the tree clean has nothing to commit (log #24730).
#[test]
fn commits_of_one_worktree_at_once_make_one_commit_and_no_error() {
    let (dir, git) = project_with_history();
    let agent = AgentId::from_u128(41);
    let wt = git.create_worktree(agent, "x100/agent-41", "main").unwrap();
    for round in 0..20 {
        write(&wt.join("work.txt"), &format!("round {round}\n"));
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(4));
        let made: Vec<_> = (0..4)
            .map(|_| {
                let (git, wt, barrier) = (Git::new(dir.path()), wt.clone(), barrier.clone());
                std::thread::spawn(move || {
                    barrier.wait();
                    git.commit(&wt, "x100: work of agent-41")
                })
            })
            .collect();
        let made: Vec<_> = made.into_iter().map(|t| t.join().unwrap()).collect();
        assert!(made.iter().all(Result::is_ok), "round {round}: {made:?}");
        let commits = made.iter().filter(|m| matches!(m, Ok(Some(_)))).count();
        assert_eq!(commits, 1, "round {round}: {made:?}");
    }
}

/// A commit git refuses says why: here another git holds the worktree's index.
#[test]
fn a_commit_git_refuses_says_why() {
    let (_dir, git) = project_with_history();
    let agent = AgentId::from_u128(42);
    let wt = git.create_worktree(agent, "x100/agent-42", "main").unwrap();
    write(&wt.join("work.txt"), "work\n");
    let admin = Command::new("git")
        .arg("-C")
        .arg(&wt)
        .args(["rev-parse", "--absolute-git-dir"])
        .output()
        .unwrap();
    let admin = String::from_utf8(admin.stdout).unwrap();
    let lock = Path::new(admin.trim()).join("index.lock");
    fs::write(&lock, "").unwrap();
    let e = git.commit(&wt, "x100: work of agent-42").unwrap_err();
    fs::remove_file(&lock).unwrap();
    let said = e.to_string();
    assert!(said.contains("index.lock"), "{said}");
}

/// The daemon's own commit of an agent's work works once the worktree has its private store and
/// its config, with no identity of the builder's: it names x100, whoever the private config names.
#[test]
fn the_daemons_commit_works_from_a_worktree_with_a_private_store() {
    let (_dir, git) = project_with_history();
    let agent = AgentId::from_u128(43);
    let branch = "x100/agent-43";
    let wt = git.create_worktree(agent, branch, "main").unwrap();
    git.private_for(&wt, branch).unwrap();
    write(&wt.join("work.txt"), "work\n");
    let made = git
        .commit(&wt, "x100: work of agent-43")
        .unwrap()
        .expect("a commit");
    let who = Command::new("git")
        .arg("-C")
        .arg(&wt)
        .args(["log", "-1", "--format=%an <%ae>", &made.0])
        .env("HOME", "/nonexistent")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&who.stdout).trim(),
        "x100 <x100@localhost>"
    );
    assert_eq!(git.resolve(branch).unwrap(), made);
}

/// A worktree put back as it was before a merge into its branch would undo that merge's work if
/// committed: the check names each such file and its merge, and nothing else (T-091).
#[test]
fn a_worktree_put_back_before_a_merge_names_what_committing_it_would_undo() {
    let (dir, git) = project_with_history();
    let main = dir.path();
    let lead = git
        .create_worktree(AgentId::from_u128(4), "x100/lead", "main")
        .unwrap();
    let worker = git
        .create_worktree(AgentId::from_u128(5), "x100/worker", "x100/lead")
        .unwrap();
    write(&worker.join("merged.txt"), "the worker's\n");
    write(&worker.join("README.md"), "the worker's readme\n");
    write(&worker.join("later.txt"), "the worker's later\n");
    fs::remove_file(worker.join("src/old.rs")).unwrap();
    git.commit(&worker, "x100: work of worker").unwrap();
    sh(
        &lead,
        &[
            "merge",
            "--no-ff",
            "-q",
            "-m",
            "x100: merge x100/worker",
            "x100/worker",
        ],
    );
    let merge = sh(&lead, &["rev-parse", "HEAD"]).trim().to_owned();
    // Changed again after the merge: not the merge's work any more.
    write(&lead.join("later.txt"), "the lead's later\n");
    git.commit(&lead, "x100: work of lead").unwrap();
    assert_eq!(
        git.undone_merges(&lead).unwrap(),
        vec![],
        "a clean worktree undoes nothing"
    );

    // The lead's files go back to main's, as a reset of its worktree leaves them.
    sh(&lead, &["checkout", "main", "--", "."]);
    fs::remove_file(lead.join("merged.txt")).unwrap();
    fs::remove_file(lead.join("later.txt")).unwrap();
    // And an edit of its own, which is not a merge's.
    write(
        &lead.join("src/main.rs"),
        "fn main() { println!(\"own\"); }\n",
    );
    let undone = git.undone_merges(&lead).unwrap();
    let named: Vec<(&str, &str, &str)> = undone
        .iter()
        .map(|u| (u.path.as_str(), u.merge.0.as_str(), u.subject.as_str()))
        .collect();
    assert_eq!(
        named,
        vec![
            ("README.md", merge.as_str(), "x100: merge x100/worker"),
            ("merged.txt", merge.as_str(), "x100: merge x100/worker"),
            ("src/old.rs", merge.as_str(), "x100: merge x100/worker"),
        ],
        "each file the merge changed and the worktree puts back, and nothing else"
    );
    // Only read: the worktree and its branch are as they were.
    assert!(!lead.join("merged.txt").exists());
    assert_eq!(sh(&lead, &["rev-parse", "x100/lead^"]).trim(), merge);
    let _ = main;
}

/// A sandbox whose tip does not follow the branch the daemon holds is refused by its import, and
/// the undo check says that: it does not compare the worktree with the daemon's older tip, which
/// still holds what the sandbox dropped (T-184).
#[test]
fn a_sandbox_tip_that_does_not_follow_its_branch_is_named_not_compared_with_the_old_tip() {
    let (_dir, git) = project_with_history();
    let project = git.project_dir().to_owned();
    let lead = git
        .create_worktree(AgentId::from_u128(4), "x100/lead", "main")
        .unwrap();
    let worker = git
        .create_worktree(AgentId::from_u128(5), "x100/worker", "x100/lead")
        .unwrap();
    write(&worker.join("merged.txt"), "the worker's\n");
    git.commit(&worker, "x100: work of worker").unwrap();
    sh(
        &lead,
        &[
            "merge",
            "--no-ff",
            "-q",
            "-m",
            "x100: merge x100/worker",
            "x100/worker",
        ],
    );
    let daemon_tip = sh(&lead, &["rev-parse", "HEAD"]).trim().to_owned();
    // The sandbox's own tip: main's tree on main, so it does not descend from the daemon's branch.
    let main = sh(&project, &["rev-parse", "main"]).trim().to_owned();
    let agent_tip = sh(
        &project,
        &[
            "commit-tree",
            "main^{tree}",
            "-p",
            &main,
            "-m",
            "the agent's own tip",
        ],
    )
    .trim()
    .to_owned();
    let p = git.private_for(&lead, "x100/lead").unwrap();
    write(&own_ref(&p), &format!("{agent_tip}\n"));
    // The worktree holds main's files, as the sandbox that wrote that tip has them.
    sh(&lead, &["read-tree", "-u", "--reset", "main"]);

    let err = git.undone_merges(&lead).unwrap_err().to_string();
    assert!(
        err.contains("does not follow"),
        "the import refusal is named: {err}"
    );
    assert!(
        !err.contains("as before"),
        "the old tip's files are not named as undone: {err}"
    );
    assert_eq!(
        sh(&project, &["rev-parse", "x100/lead"]).trim(),
        daemon_tip,
        "the daemon's branch stays where it was"
    );
    let err = git
        .commit(&lead, "x100: work of lead")
        .unwrap_err()
        .to_string();
    assert!(err.contains("does not follow"), "{err}");
}

/// A worktree that follows its branch commits after a merge deleted files: the deletion is the
/// merge's own work, so nothing is named and the commit goes through (T-184).
#[test]
fn a_worktree_following_its_branch_commits_after_a_merge_deleted_files() {
    let (_dir, git) = project_with_history();
    let lead = git
        .create_worktree(AgentId::from_u128(4), "x100/lead", "main")
        .unwrap();
    let worker = git
        .create_worktree(AgentId::from_u128(5), "x100/worker", "x100/lead")
        .unwrap();
    fs::remove_file(worker.join("src/old.rs")).unwrap();
    git.commit(&worker, "x100: work of worker").unwrap();
    sh(
        &lead,
        &[
            "merge",
            "--no-ff",
            "-q",
            "-m",
            "x100: merge x100/worker",
            "x100/worker",
        ],
    );
    let p = git.private_for(&lead, "x100/lead").unwrap();
    commit_inside(&git, &lead, &p, "after.txt");
    assert_eq!(
        git.undone_merges(&lead).unwrap(),
        vec![],
        "a deletion the merge made undoes nothing"
    );
    git.commit(&lead, "x100: work of lead").unwrap();
    assert!(!lead.join("src/old.rs").exists());
    assert!(lead.join("after.txt").exists());
}

#[test]
fn an_unresolvable_worktree_head_names_the_path_ref_and_expected_branch_before_comparison() {
    for previous_tip in [false, true] {
        let (dir, git) = project_with_history();
        let branch = "x100/lead";
        let path = git
            .create_worktree(AgentId::from_u128(1), branch, "main")
            .unwrap();
        git.private_for(&path, branch).unwrap();
        let own = sh(dir.path(), &["rev-parse", branch]);
        let topic = "refs/heads/saved-topic";
        if previous_tip {
            sh(dir.path(), &["update-ref", topic, "main"]);
        }
        sh(&path, &["symbolic-ref", "HEAD", topic]);
        if previous_tip {
            sh(dir.path(), &["update-ref", "-d", topic]);
        }
        write(&path.join("pending"), "keep me");
        let before = files_of(&path);
        let err = git.undone_merges(&path).unwrap_err().to_string();
        assert!(
            err.contains(&path.display().to_string())
                && err.contains(topic)
                && err.contains(branch),
            "{err}"
        );
        assert_eq!(
            git.commit(&path, "daemon commit").unwrap_err().to_string(),
            err
        );
        assert_eq!(
            git.checkpoint(&path, "repair").unwrap_err().to_string(),
            err
        );
        assert_eq!(sh(dir.path(), &["rev-parse", branch]), own);
        assert_eq!(files_of(&path), before);
        assert_eq!(sh(&path, &["symbolic-ref", "HEAD"]).trim(), topic);
    }
}

#[test]
fn preparing_a_repair_sandbox_keeps_the_private_topic_and_missing_registered_ref() {
    let (dir, git) = project_with_history();
    let branch = "x100/lead";
    let path = git
        .create_worktree(AgentId::from_u128(1), branch, "main")
        .unwrap();
    let private = git.private_for(&path, branch).unwrap();
    let tip = sh(&path, &["rev-parse", "HEAD"]);
    let topic = "refs/heads/saved-topic";
    let saved = private.common.join(topic);
    write(&saved, &tip);
    sh(&path, &["symbolic-ref", "HEAD", topic]);
    fs::remove_file(own_ref(&private)).unwrap();
    sh(
        dir.path(),
        &["update-ref", "-d", &format!("refs/heads/{branch}")],
    );
    let refs = sh(dir.path(), &["show-ref"]);
    let refreshed = git.private_for(&path, branch).unwrap();
    assert_eq!(
        fs::read_to_string(refreshed.common.join(topic)).unwrap(),
        tip
    );
    assert!(!own_ref(&refreshed).exists());
    assert_eq!(sh(dir.path(), &["show-ref"]), refs);
    assert_eq!(sh(&path, &["symbolic-ref", "HEAD"]).trim(), topic);
}
