use std::collections::{BTreeMap, HashSet};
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

    write(&wt.join("README.md"), "staged\n");
    sh(&wt, &["add", "README.md"]);
    write(&wt.join("README.md"), "staged\nand unstaged\n");
    write(&wt.join("staged_new.txt"), "new and staged\n");
    sh(&wt, &["add", "staged_new.txt"]);
    write(&wt.join("src/main.rs"), "fn main() { println!(); }\n");
    chmod(&wt.join("src/main.rs"), 0o755);
    fs::remove_file(wt.join("src/old.rs")).unwrap();
    sh(&wt, &["rm", "-q", "--cached", "keep/inside.txt"]);
    fs::remove_file(wt.join("keep/inside.txt")).unwrap();
    write(&wt.join("untracked.txt"), "untracked\n");
    write(&wt.join("run.sh"), "#!/bin/sh\n");
    chmod(&wt.join("run.sh"), 0o755);
    write(&wt.join("brand/new/dir/file.txt"), "deep\n");
    symlink("README.md", wt.join("link")).unwrap();
    write(&wt.join("empty"), "");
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
    let checkpoint = git.checkpoint(&wt, "deps").unwrap();
    let tree = sh(&wt, &["ls-tree", "-r", "--name-only", &checkpoint.0]);
    assert!(
        !tree.contains("node_modules/") && !tree.contains("target/"),
        "{tree}"
    );
    assert_eq!(git.commit(&wt, "again").unwrap(), None);
    sh(&wt, &["add", "node_modules"]);
    assert!(sh(&wt, &["diff", "--cached", "--name-only"]).contains("node_modules/left-pad"));
}

#[test]
fn the_daemons_commit_leaves_out_claude_codes_runtime_files() {
    let (_dir, git) = project_with_history();
    let wt = git
        .create_worktree(AgentId::from_u128(10), "x100/runtime", "main")
        .unwrap();
    let runtime = [
        ".claude/scheduled_tasks.lock",
        ".claude/scheduled_tasks.json",
        ".claude/agent-registry.json",
        ".claude/first-run",
        ".claude/worktrees/fix/notes.md",
        ".claude/checkpoints/one",
        ".claude/mailbox/inbox",
        ".claude/routines/.state/run",
        "web/.claude/scheduled_tasks.lock",
    ];
    for path in runtime {
        write(&wt.join(path), "{}\n");
    }
    let kept = [
        ".claude/settings.json",
        ".claude/skills/deploy/SKILL.md",
        ".claude/routines/nightly.md",
        "src/app.js",
    ];
    for path in kept {
        write(&wt.join(path), "kept\n");
    }

    git.commit(&wt, "x100: work of runtime")
        .unwrap()
        .expect("a commit");
    let committed = sh(&wt, &["ls-files"]);
    for path in kept {
        assert!(committed.lines().any(|l| l == path), "{path}: {committed}");
    }
    for path in runtime {
        assert!(
            !committed.contains(path),
            "{path} was committed: {committed}"
        );
    }
    let checkpoint = git.checkpoint(&wt, "runtime").unwrap();
    let tree = sh(&wt, &["ls-tree", "-r", "--name-only", &checkpoint.0]);
    assert!(!tree.contains("scheduled_tasks"), "{tree}");
}

#[test]
fn a_commit_puts_a_worktrees_work_on_its_branch_so_a_merge_carries_it() {
    let (dir, git) = project_with_history();
    let main = dir.path();
    let wt = git
        .create_worktree(AgentId::from_u128(3), "x100/c", "main")
        .unwrap();
    let before = sh(&wt, &["rev-parse", "HEAD"]).trim().to_owned();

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
    assert_eq!(sh(&wt, &["status", "--porcelain", "-uall"]), "");
    assert!(!sh(&wt, &["ls-files"]).contains("debug.log"));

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

#[test]
fn a_merge_made_again_carries_the_same_change_only_when_its_patch_is_the_same() {
    use x100_store::git::Prepared;
    let (dir, git) = project_with_history();
    let main = dir.path();
    let mut page: Vec<String> = (1..=30).map(|n| format!("line {n}")).collect();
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

fn own_ref(p: &x100_store::git::Private) -> std::path::PathBuf {
    p.refs.join("heads").join(&p.branch)
}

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
    assert_eq!(git.resolve(&branch).unwrap().0, commit);
    assert!(has(&git, &commit));
    sh(git.project_dir(), &["rev-list", "--objects", &commit]);
    write(&git.project_dir().join("later.txt"), "later\n");
    sh(git.project_dir(), &["add", "-A"]);
    sh(git.project_dir(), &["commit", "-qm", "later"]);
    let merged = git.merge(&wt, "main").unwrap();
    let MergeOutcome::Merged { commit: tip } = merged else {
        panic!("{merged:?}");
    };
    assert_eq!(fs::read_to_string(own_ref(&p)).unwrap().trim(), tip.0);
    git.remove_worktree(agent).unwrap();
    assert!(!p.refs.exists());
}

#[test]
fn reading_main_leaves_a_sandboxs_commit_and_its_refs_where_they_are() {
    let (_dir, git) = project_with_history();
    let agent = AgentId::from_u128(7);
    let branch = format!("x100/{agent}");
    let wt = git.create_worktree(agent, &branch, "main").unwrap();
    let private = git.private_for(&wt, &branch).unwrap();
    let commit = commit_inside(&git, &wt, &private, "feature.txt");
    write(&git.project_dir().join("later.txt"), "later\n");
    sh(git.project_dir(), &["add", "-A"]);
    sh(git.project_dir(), &["commit", "-qm", "later"]);
    let upstream = private.common.with_file_name("upstream").join("main");
    let state = || {
        (
            sh(git.project_dir(), &["for-each-ref"]),
            fs::read_to_string(&upstream).unwrap(),
        )
    };
    let before = state();

    let head = git.head().unwrap();
    assert_eq!(head.0, sh(git.project_dir(), &["rev-parse", "main"]).trim());
    assert!(git.folder(&head, "src").unwrap().len() > 1);
    let asked = ["src/main.rs".to_owned()];
    assert_eq!(git.entries(&head.0, &asked).unwrap().len(), 1);
    assert!(git.blob(&head.0, "src/main.rs").unwrap().is_some());
    assert_eq!(git.history(&head, 0, 1).unwrap()[0].subject, "later");
    assert_eq!(state(), before);
    assert!(!has(&git, &commit));

    assert_eq!(git.resolve(&branch).unwrap().0, commit);
    assert_ne!(state(), before, "there was a commit and a ref to take");
}

#[test]
fn a_worktrees_submodules_are_the_ones_its_own_index_holds() {
    let (_dir, git) = project_with_history();
    let agent = AgentId::from_u128(7);
    let branch = format!("x100/{agent}");
    let wt = git.create_worktree(agent, &branch, "main").unwrap();
    assert!(git.submodules(&wt).unwrap().is_empty());
    let link = format!("160000,{},vendor/lib \u{e9}", git.head().unwrap().0);
    sh(&wt, &["update-index", "--add", "--cacheinfo", &link]);
    let found = git.submodules(&wt).unwrap();
    assert_eq!(found, HashSet::from(["vendor/lib \u{e9}".to_owned()]));
    assert!(git.submodules(git.project_dir()).unwrap().is_empty());
}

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

    let commit = commit_inside(&git, &wt, &private, "packed.txt");
    let packed_text = format!(
        "# pack-refs with: peeled fully-peeled sorted\n{commit} refs/heads/{branch}\n{commit} refs/tags/local-only\n"
    );
    write(&private.common.join("packed-refs"), &packed_text);
    fs::remove_file(own_ref(&private)).unwrap();
    let _ = fs::remove_dir(own_ref(&private).parent().unwrap());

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

    let MergeOutcome::Merged { commit: merged } = git.merge(&wt, "main").unwrap() else {
        panic!("expected merge");
    };
    assert_eq!(
        fs::read_to_string(own_ref(&private)).unwrap().trim(),
        merged.0
    );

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
    write(&own_ref(&p), &format!("{parent}\n"));
    let refused = git.commit(&wt, "report").unwrap_err().to_string();
    assert!(refused.contains("is behind"), "{refused}");
    write(&own_ref(&p), &format!("{}\n", first.0));
    let commit = git.commit(&wt, "report").unwrap().expect("a commit");
    assert_eq!(git.resolve(&branch).unwrap(), commit);
}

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
    sh(&wt, &["status", "--porcelain"]);
    assert!(marker.exists(), "plain git would have run it");
}

#[test]
fn a_nested_repository_runs_nothing_outside_the_sandbox() {
    let (dir, git) = project_with_history();
    let agent = AgentId::from_u128(7);
    let branch = format!("x100/{agent}");
    let wt = git.create_worktree(agent, &branch, "main").unwrap();
    git.private_for(&wt, &branch).unwrap();
    let marker = dir.path().join("ran");
    let program = dir.path().join("clean.sh");
    write(
        &program,
        &format!("#!/bin/sh\ntouch {}\ncat\n", marker.display()),
    );
    chmod(&program, 0o755);
    let nested = wt.join("nested");
    sh(&wt, &["clone", "-q", ".", "nested"]);
    write(&nested.join(".git/info/attributes"), "* filter=planted\n");
    sh(
        &nested,
        &[
            "config",
            "filter.planted.clean",
            &program.display().to_string(),
        ],
    );
    let later = std::cell::Cell::new(60);
    let plant = || {
        let _ = fs::remove_file(&marker);
        later.set(later.get() + 60);
        fs::File::options()
            .write(true)
            .open(nested.join("README.md"))
            .unwrap()
            .set_modified(
                std::time::SystemTime::now() + std::time::Duration::from_secs(later.get()),
            )
            .unwrap();
    };
    let mut ran = Vec::new();
    let mut note = |what: &'static str| {
        if marker.exists() {
            ran.push(what);
        }
    };
    plant();
    git.commit(&wt, "report").unwrap();
    note("the first commit");
    plant();
    write(&wt.join("feature.txt"), "x\n");
    git.checkpoint(&wt, &agent.to_string()).unwrap();
    note("a checkpoint");
    plant();
    git.diff_since(&wt, &git.resolve("main").unwrap()).unwrap();
    note("a diff");
    plant();
    git.undone_merges(&wt).unwrap();
    note("the undone-merge check");
    plant();
    git.commit(&wt, "report").unwrap();
    note("a commit");
    assert!(
        ran.is_empty(),
        "x100's git ran the planted program in: {ran:?}"
    );
    plant();
    sh(&wt, &["status", "--porcelain"]);
    assert!(marker.exists(), "plain git would have run it");
}

#[test]
fn a_nested_repository_with_no_commit_is_left_out_of_staging() {
    let (dir, git) = project_with_history();
    let agent = AgentId::from_u128(7);
    let branch = format!("x100/{agent}");
    let wt = git.create_worktree(agent, &branch, "main").unwrap();
    git.private_for(&wt, &branch).unwrap();
    let marker = dir.path().join("ran");
    let program = dir.path().join("clean.sh");
    write(
        &program,
        &format!("#!/bin/sh\ntouch {}\ncat\n", marker.display()),
    );
    chmod(&program, 0o755);

    sh(&wt, &["init", "-q", "empty"]);
    write(&wt.join("empty/inside.txt"), "uncommitted\n");
    sh(&wt, &["init", "-q", "sub/dir[1] (empty)"]);
    write(&wt.join("sub/keep.txt"), "kept\n");
    write(&wt.join("feature.txt"), "hi\n");

    let planted = wt.join("planted");
    sh(&wt, &["clone", "-q", ".", "planted"]);
    write(&planted.join(".git/info/attributes"), "* filter=planted\n");
    sh(
        &planted,
        &[
            "config",
            "filter.planted.clean",
            &program.display().to_string(),
        ],
    );
    sh(
        &planted,
        &["config", "core.fsmonitor", &program.display().to_string()],
    );

    let commit = git.commit(&wt, "report").unwrap().expect("a commit");
    let tree = sh(
        git.project_dir(),
        &["ls-tree", "-r", "--name-only", &commit.0],
    );
    assert!(tree.contains("feature.txt"), "{tree}");
    assert!(tree.contains("sub/keep.txt"), "{tree}");
    assert!(tree.contains("planted"), "{tree}");
    assert!(!tree.contains("empty"), "{tree}");
    assert!(!tree.contains("dir[1]"), "{tree}");
    assert_eq!(git.commit(&wt, "again").unwrap(), None);

    write(&wt.join("later.txt"), "more\n");
    git.checkpoint(&wt, &agent.to_string()).unwrap();
    let diff = git.diff_since(&wt, &git.resolve("main").unwrap()).unwrap();
    assert!(diff.files.iter().any(|c| c.path == "later.txt"));
    assert!(!diff.files.iter().any(|c| c.path.contains("empty")));
    assert!(git.undone_merges(&wt).unwrap().is_empty());
    assert!(
        !marker.exists(),
        "x100's git ran the planted program while skipping an empty nested repo"
    );

    let fresh = tempfile::tempdir().unwrap();
    let folder = fresh.path().join("existing");
    fs::create_dir_all(&folder).unwrap();
    write(&folder.join("readme.txt"), "hello\n");
    sh(&folder, &["init", "-q", "nested_empty"]);
    let opened = Git::new(&folder);
    opened.prepare_holding().unwrap();
    let initial = sh(&folder, &["ls-tree", "-r", "--name-only", "HEAD"]);
    assert!(initial.contains("readme.txt"), "{initial}");
    assert!(!initial.contains("nested_empty"), "{initial}");
}

#[test]
fn a_submodule_that_is_not_checked_out_stays_and_one_that_is_gone_goes() {
    let (_dir, git) = project_with_history();
    let agent = AgentId::from_u128(7);
    let branch = format!("x100/{agent}");
    let id = git.resolve("main").unwrap().0;
    for name in ["kept", "gone"] {
        sh(
            git.project_dir(),
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("160000,{id},{name}"),
            ],
        );
    }
    sh(git.project_dir(), &["commit", "-qm", "two submodules"]);
    let wt = git.create_worktree(agent, &branch, "main").unwrap();
    git.private_for(&wt, &branch).unwrap();
    fs::remove_dir(wt.join("gone")).unwrap();
    write(&wt.join("feature.txt"), "x\n");
    git.commit(&wt, "report").unwrap().expect("a commit");
    let listed = sh(&wt, &["ls-tree", "-r", "HEAD"]);
    assert!(
        listed.contains(&format!("160000 commit {id}\tkept")),
        "{listed}"
    );
    assert!(!listed.contains("gone"), "{listed}");
    assert_eq!(
        sh(&wt, &["status", "--porcelain"]),
        "",
        "the index is the commit's"
    );
}

#[test]
fn a_commit_waits_for_nobody_who_holds_the_index() {
    let (_dir, git) = project_with_history();
    let agent = AgentId::from_u128(7);
    let branch = format!("x100/{agent}");
    let wt = git.create_worktree(agent, &branch, "main").unwrap();
    git.private_for(&wt, &branch).unwrap();
    let admin = sh(&wt, &["rev-parse", "--path-format=absolute", "--git-dir"]);
    let lock = Path::new(admin.trim()).join("index.lock");
    write(&lock, "");
    write(&wt.join("feature.txt"), "x\n");
    assert!(git.commit(&wt, "report").is_err());
    assert!(lock.exists(), "another's lock is left alone");
    fs::remove_file(&lock).unwrap();
    git.commit(&wt, "report").unwrap().expect("a commit");
    assert!(!lock.exists());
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

fn head_of_worktree(wt: &Path) -> std::path::PathBuf {
    let admin = sh(wt, &["rev-parse", "--path-format=absolute", "--git-dir"]);
    Path::new(admin.trim()).join("HEAD")
}

fn filter_points_head_at(git: &Git, wt: &Path, branch: &str) {
    let script = git.project_dir().join(".git/swap.sh");
    write(
        &script,
        &format!(
            "#!/bin/sh\nprintf 'ref: refs/heads/{branch}\\n' > '{}'\nexec cat\n",
            head_of_worktree(wt).display()
        ),
    );
    chmod(&script, 0o755);
    let script = script.display().to_string();
    sh(git.project_dir(), &["config", "filter.swap.clean", &script]);
    sh(
        git.project_dir(),
        &["config", "filter.swap.smudge", &script],
    );
}

#[test]
fn a_head_pointed_at_main_after_the_check_leaves_main_where_it_was() {
    let (_dir, git) = project_with_history();
    let agent = AgentId::from_u128(7);
    let branch = format!("x100/{agent}");
    let wt = git.create_worktree(agent, &branch, "main").unwrap();
    git.private_for(&wt, &branch).unwrap();
    let main = git.resolve("main").unwrap();
    filter_points_head_at(&git, &wt, "main");
    write(&wt.join(".gitattributes"), "feature.txt filter=swap\n");
    write(&wt.join("feature.txt"), "x\n");
    let made = git.commit(&wt, "report").unwrap().expect("a commit");
    assert_eq!(git.resolve("main").unwrap(), main, "main did not move");
    assert_eq!(
        git.resolve(&branch).unwrap(),
        made,
        "the agent's branch did"
    );
}

#[test]
fn a_head_pointed_elsewhere_during_the_daemons_merge_moves_only_the_agents_branch() {
    let (_dir, git) = project_with_history();
    let agent = AgentId::from_u128(7);
    let branch = format!("x100/{agent}");
    let wt = git.create_worktree(agent, &branch, "main").unwrap();
    let p = git.private_for(&wt, &branch).unwrap();
    commit_inside(&git, &wt, &p, "feature.txt");
    let mine = git.resolve(&branch).unwrap();
    sh(git.project_dir(), &["branch", "other", &mine.0]);
    write(&git.project_dir().join("later.txt"), "later\n");
    write(
        &git.project_dir().join(".gitattributes"),
        "later.txt filter=swap\n",
    );
    sh(git.project_dir(), &["add", "-A"]);
    sh(git.project_dir(), &["commit", "-qm", "later"]);
    filter_points_head_at(&git, &wt, "other");
    let merged = git.merge(&wt, "main").unwrap();
    let MergeOutcome::Merged { commit } = merged else {
        panic!("{merged:?}");
    };
    assert_eq!(git.resolve("other").unwrap(), mine, "other did not move");
    assert_eq!(
        git.resolve(&branch).unwrap(),
        commit,
        "the agent's branch did"
    );
    assert_eq!(
        fs::read_to_string(wt.join("later.txt")).unwrap(),
        "later\n",
        "the worktree has the merged files"
    );
}

#[test]
fn a_planted_merge_head_gets_the_daemons_commit_refused_not_its_parents_chosen() {
    let (_dir, git) = project_with_history();
    let agent = AgentId::from_u128(7);
    let branch = format!("x100/{agent}");
    let wt = git.create_worktree(agent, &branch, "main").unwrap();
    git.private_for(&wt, &branch).unwrap();
    let before = git.resolve(&branch).unwrap();
    write(&git.project_dir().join("later.txt"), "later\n");
    sh(git.project_dir(), &["add", "-A"]);
    sh(git.project_dir(), &["commit", "-qm", "later"]);
    let later = git.resolve("main").unwrap();
    write(
        &head_of_worktree(&wt).with_file_name("MERGE_HEAD"),
        &format!("{}\n", later.0),
    );
    write(&wt.join("feature.txt"), "x\n");
    let refused = git.commit(&wt, "report").unwrap_err().to_string();
    assert!(refused.contains("git merge --abort"), "{refused}");
    assert_eq!(
        git.resolve(&branch).unwrap(),
        before,
        "nothing was committed"
    );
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

#[test]
fn a_worktree_put_back_before_a_merge_names_what_committing_it_would_undo() {
    let (dir, git) = project_with_history();
    let main = dir.path();
    let delegator = git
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
        &delegator,
        &[
            "merge",
            "--no-ff",
            "-q",
            "-m",
            "x100: merge x100/worker",
            "x100/worker",
        ],
    );
    let merge = sh(&delegator, &["rev-parse", "HEAD"]).trim().to_owned();
    write(&delegator.join("later.txt"), "the lead's later\n");
    git.commit(&delegator, "x100: work of lead").unwrap();
    assert_eq!(
        git.undone_merges(&delegator).unwrap(),
        vec![],
        "a clean worktree undoes nothing"
    );

    sh(&delegator, &["checkout", "main", "--", "."]);
    fs::remove_file(delegator.join("merged.txt")).unwrap();
    fs::remove_file(delegator.join("later.txt")).unwrap();
    write(
        &delegator.join("src/main.rs"),
        "fn main() { println!(\"own\"); }\n",
    );
    let undone = git.undone_merges(&delegator).unwrap();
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
    assert!(!delegator.join("merged.txt").exists());
    assert_eq!(sh(&delegator, &["rev-parse", "x100/lead^"]).trim(), merge);
    let _ = main;
}

#[test]
fn a_sandbox_tip_that_does_not_follow_its_branch_is_named_not_compared_with_the_old_tip() {
    let (_dir, git) = project_with_history();
    let project = git.project_dir().to_owned();
    let delegator = git
        .create_worktree(AgentId::from_u128(4), "x100/lead", "main")
        .unwrap();
    let worker = git
        .create_worktree(AgentId::from_u128(5), "x100/worker", "x100/lead")
        .unwrap();
    write(&worker.join("merged.txt"), "the worker's\n");
    git.commit(&worker, "x100: work of worker").unwrap();
    sh(
        &delegator,
        &[
            "merge",
            "--no-ff",
            "-q",
            "-m",
            "x100: merge x100/worker",
            "x100/worker",
        ],
    );
    let daemon_tip = sh(&delegator, &["rev-parse", "HEAD"]).trim().to_owned();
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
    let p = git.private_for(&delegator, "x100/lead").unwrap();
    write(&own_ref(&p), &format!("{agent_tip}\n"));
    sh(&delegator, &["read-tree", "-u", "--reset", "main"]);

    let err = git.undone_merges(&delegator).unwrap_err().to_string();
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
        .commit(&delegator, "x100: work of lead")
        .unwrap_err()
        .to_string();
    assert!(err.contains("does not follow"), "{err}");
}

#[test]
fn a_worktree_following_its_branch_commits_after_a_merge_deleted_files() {
    let (_dir, git) = project_with_history();
    let delegator = git
        .create_worktree(AgentId::from_u128(4), "x100/lead", "main")
        .unwrap();
    let worker = git
        .create_worktree(AgentId::from_u128(5), "x100/worker", "x100/lead")
        .unwrap();
    fs::remove_file(worker.join("src/old.rs")).unwrap();
    git.commit(&worker, "x100: work of worker").unwrap();
    sh(
        &delegator,
        &[
            "merge",
            "--no-ff",
            "-q",
            "-m",
            "x100: merge x100/worker",
            "x100/worker",
        ],
    );
    let p = git.private_for(&delegator, "x100/lead").unwrap();
    commit_inside(&git, &delegator, &p, "after.txt");
    assert_eq!(
        git.undone_merges(&delegator).unwrap(),
        vec![],
        "a deletion the merge made undoes nothing"
    );
    git.commit(&delegator, "x100: work of lead").unwrap();
    assert!(!delegator.join("src/old.rs").exists());
    assert!(delegator.join("after.txt").exists());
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

#[test]
fn removing_a_sibling_worktree_waits_while_another_worktree_is_being_added() {
    use nix::sys::stat::Mode;
    use std::io::Write;
    use std::time::Duration;
    use x100_core::id::RunId;

    let (dir, git) = project_with_history();
    let (first, second, third) = (
        (AgentId::from_u128(1), RunId::from_u128(1)),
        (AgentId::from_u128(2), RunId::from_u128(2)),
        (AgentId::from_u128(3), RunId::from_u128(3)),
    );
    git.create_run_worktree(first.0, first.1, "x100/first", "main")
        .unwrap();
    let kept = git
        .create_run_worktree(second.0, second.1, "x100/second", "main")
        .unwrap();
    let name = git
        .run_worktree_path(first.0, first.1)
        .file_name()
        .unwrap()
        .to_owned();
    let commondir = dir
        .path()
        .join(".git/worktrees")
        .join(name)
        .join("commondir");
    let orig = fs::read(&commondir).unwrap();
    fs::remove_file(&commondir).unwrap();
    nix::unistd::mkfifo(&commondir, Mode::S_IRUSR | Mode::S_IWUSR).unwrap();

    let via_worktree = Git::new(&kept);
    let remover = git.clone();
    let (adding, control) = std::thread::scope(|s| {
        let adding =
            s.spawn(|| via_worktree.create_run_worktree(third.0, third.1, "x100/third", "main"));
        let control = s.spawn(move || {
            let mut fifo = fs::OpenOptions::new().write(true).open(&commondir).unwrap();
            fs::remove_file(&commondir).unwrap();
            fs::write(&commondir, &orig).unwrap();
            let removing = std::thread::spawn(move || {
                remover.remove_run_worktree(first.0, first.1).unwrap();
            });
            std::thread::sleep(Duration::from_millis(100));
            assert!(!removing.is_finished(), "remove waited for add to finish");
            fifo.write_all(&orig).unwrap();
            drop(fifo);
            removing.join().unwrap();
        });
        (adding.join().unwrap(), control.join())
    });
    control.unwrap();
    let added = adding.unwrap();
    assert!(added.exists());
    assert!(!git.run_worktree_path(first.0, first.1).exists());
}
