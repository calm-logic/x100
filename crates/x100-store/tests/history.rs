use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;

use x100_core::git::CommitId;
use x100_core::review::{FileBody, FileDiff, LineKind, PAGE_LINES};
use x100_store::Git;
use x100_store::git::{CredentialFiles, DiffPage, Entry};

const COMMIT_DATE: &str = "2020-01-02T00:00:00Z";

fn sh(dir: &Path, args: &[&str]) -> String {
    sh_at(dir, args, COMMIT_DATE)
}

fn sh_at(dir: &Path, args: &[&str], date: &str) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .env("GIT_AUTHOR_DATE", date)
        .env("GIT_COMMITTER_DATE", date)
        .args(args)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_owned()
}

fn commit(dir: &Path, files: &[(&str, &str)], message: &str) -> CommitId {
    for (path, text) in files {
        let at = dir.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    commit_all(dir, message)
}

fn commit_all(dir: &Path, message: &str) -> CommitId {
    sh(dir, &["add", "-A"]);
    sh(dir, &["commit", "-q", "-m", message]);
    CommitId(sh(dir, &["rev-parse", "HEAD"]))
}

fn repository() -> (tempfile::TempDir, Git) {
    let dir = tempfile::tempdir().unwrap();
    sh(dir.path(), &["init", "-q", "-b", "main"]);
    let git = Git::new(dir.path());
    (dir, git)
}

fn changes(git: &Git, commit: &CommitId, credentials: CredentialFiles) -> DiffPage {
    let base = git.first_parent(commit).unwrap();
    let base = base.unwrap_or_else(|| git.empty_tree().unwrap());
    git.diff_page(&base, commit, 0, PAGE_LINES, credentials)
        .unwrap()
}

fn lines(file: &FileDiff) -> Vec<(LineKind, &str)> {
    let FileBody::Hunks(hunks) = &file.body else {
        panic!("{} has no hunks: {:?}", file.path, file.body)
    };
    hunks
        .iter()
        .flat_map(|h| &h.lines)
        .map(|l| (l.kind, l.text.as_str()))
        .collect()
}

#[test]
fn history_is_read_newest_first_in_pages_and_only_full_reachable_commits_are_known() {
    let (dir, git) = repository();
    let dir = dir.path();
    let first = commit(dir, &[("a.txt", "a\n")], "First\n\nWhy it starts.\n");
    sh(dir, &["checkout", "-q", "-b", "side"]);
    let side = commit(dir, &[("side.txt", "s\n")], "On the side");
    sh(dir, &["checkout", "-q", "main"]);
    let second = commit(dir, &[("a.txt", "b\n")], "Second");
    sh(dir, &["merge", "-q", "--no-ff", "-m", "Both", "side"]);
    let merge = CommitId(sh(dir, &["rev-parse", "HEAD"]));
    sh(dir, &["checkout", "-q", "-b", "elsewhere"]);
    let elsewhere = commit(dir, &[("b.txt", "b\n")], "Not on main");

    let all = git.history(&merge, 0, 10).unwrap();
    assert_eq!(all.len(), 4);
    assert_eq!(all[0].commit, merge);
    assert_eq!(all[0].parents, [second, side]);
    assert_eq!(all[0].author, "t");
    assert_eq!(all[0].subject, "Both");
    assert_eq!(all[3].commit, first);
    assert!(all[3].parents.is_empty());
    assert_eq!(all[3].subject, "First");
    assert_eq!(git.history(&merge, 1, 2).unwrap(), all[1..3]);
    assert!(git.history(&merge, 9, 2).unwrap().is_empty());
    assert_eq!(git.message_body(&first).unwrap().trim(), "Why it starts.");

    assert!(git.reaches(&merge, &first).unwrap());
    assert!(git.reaches(&merge, &merge).unwrap());
    let tree = CommitId(sh(dir, &["rev-parse", "main^{tree}"]));
    let unknown = CommitId("0123456789".repeat(4));
    let short = CommitId(first.0[..10].to_owned());
    for other in [elsewhere, tree, unknown, short, CommitId("main".into())] {
        assert!(!git.reaches(&merge, &other).unwrap(), "{}", other.0);
    }
}

#[test]
fn history_pages_put_children_before_parents_with_equal_or_skewed_dates() {
    for root_date in [COMMIT_DATE, "2020-01-03T00:00:00Z"] {
        let (dir, git) = repository();
        let dir = dir.path();
        sh_at(
            dir,
            &["commit", "-q", "--allow-empty", "-m", "Root"],
            root_date,
        );
        sh(dir, &["checkout", "-q", "-b", "side"]);
        sh_at(
            dir,
            &["commit", "-q", "--allow-empty", "-m", "Side"],
            "2020-01-01T00:00:00Z",
        );
        sh(dir, &["checkout", "-q", "main"]);
        sh(dir, &["commit", "-q", "--allow-empty", "-m", "Main"]);
        sh(dir, &["merge", "-q", "--no-ff", "-m", "Merge", "side"]);
        let head = git.head().unwrap();

        for (skip, expected) in [
            (0, &["Merge", "Main"][..]),
            (2, &["Side", "Root"]),
            (4, &[]),
        ] {
            let subjects: Vec<_> = git
                .history(&head, skip, 2)
                .unwrap()
                .into_iter()
                .map(|commit| commit.subject)
                .collect();
            assert_eq!(subjects, expected, "{root_date}, skip {skip}");
        }
    }
}

#[test]
fn a_file_that_becomes_a_link_keeps_the_files_after_it_with_their_own_lines() {
    let (dir, git) = repository();
    let dir = dir.path();
    let first = commit(
        dir,
        &[("a.txt", "plain\n"), ("z.txt", "before\n")],
        "Two files",
    );
    assert_eq!(
        lines(&changes(&git, &first, CredentialFiles::Withheld).files[0]),
        [(LineKind::Added, "plain")]
    );
    std::fs::remove_file(dir.join("a.txt")).unwrap();
    symlink("z.txt", dir.join("a.txt")).unwrap();
    std::fs::write(dir.join("z.txt"), "after\n").unwrap();
    let second = commit_all(dir, "A link");
    let page = changes(&git, &second, CredentialFiles::Withheld);
    let paths: Vec<&str> = page.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["a.txt", "z.txt"]);
    assert_eq!(
        lines(&page.files[0]),
        [(LineKind::Removed, "plain"), (LineKind::Added, "z.txt")]
    );
    assert_eq!(
        lines(&page.files[1]),
        [(LineKind::Removed, "before"), (LineKind::Added, "after")]
    );
    let listed = git.folder(&second, "").unwrap();
    assert_eq!(listed[0], ("a.txt".to_owned(), Entry::Link));
    assert!(matches!(listed[1].1, Entry::File { size: 6 }));
}

#[test]
fn a_page_over_its_bytes_leaves_out_the_huge_file_and_keeps_the_small_one() {
    let (dir, git) = repository();
    let huge = "x".repeat(3 * 1024 * 1024);
    let id = commit(
        dir.path(),
        &[("huge.txt", huge.as_str()), ("small.txt", "small\n")],
        "One long line",
    );
    let page = changes(&git, &id, CredentialFiles::Withheld);
    assert_eq!(page.files[0].path, "huge.txt");
    assert_eq!(page.files[0].body, FileBody::TooLarge { lines: 1 });
    assert_eq!(lines(&page.files[1]), [(LineKind::Added, "small")]);
}

#[test]
fn credential_files_are_named_without_their_lines_even_when_renamed_away() {
    let (dir, git) = repository();
    let dir = dir.path();
    let text = "KEY=never\n".repeat(20);
    let first = commit(
        dir,
        &[("web/.env", text.as_str()), ("a.txt", "a\n")],
        "A made-up key",
    );
    sh(dir, &["mv", "web/.env", "plain.txt"]);
    let second = commit_all(dir, "Renamed");
    for (id, path) in [(&first, "web/.env"), (&second, "plain.txt")] {
        let page = changes(&git, id, CredentialFiles::Withheld);
        let file = page.files.iter().find(|f| f.path == path).unwrap();
        assert_eq!(file.body, FileBody::Credentials, "{path}");
        assert!(!format!("{page:?}").contains("never"));
    }
    let shown = changes(&git, &first, CredentialFiles::Shown);
    assert!(format!("{shown:?}").contains("KEY=never"));
}

#[test]
fn a_deleted_file_cannot_select_the_withheld_contents_of_its_replacement_folder() {
    for oversized in [false, true] {
        let (dir, git) = repository();
        let dir = dir.path();
        commit(dir, &[("a", "old\n"), ("z.txt", "before\n")], "Before");
        std::fs::remove_file(dir.join("a")).unwrap();
        let pad = "x".repeat(if oversized { 3 * 1024 * 1024 } else { 1 });
        let id = commit(
            dir,
            &[
                ("a/.env", "omitted fixture\n"),
                ("middle", &pad),
                ("z.txt", "after\n"),
            ],
            "After",
        );
        let page = changes(&git, &id, CredentialFiles::Withheld);
        let file = |name: &str| page.files.iter().find(|f| f.path == name).unwrap();
        assert_eq!(file("a/.env").body, FileBody::Credentials);
        assert_eq!(lines(file("a")), [(LineKind::Removed, "old")]);
        assert_eq!(
            lines(file("z.txt")),
            [(LineKind::Removed, "before"), (LineKind::Added, "after")]
        );
        assert!(!format!("{page:?}").contains("omitted fixture"));
    }
}

#[test]
fn a_gitlink_is_a_file_in_the_patch_even_though_it_names_a_folder() {
    let (dir, git) = repository();
    let dir = dir.path();
    let base = commit(dir, &[("readme", "Submodule example\n")], "Initial");
    let link = format!("160000,{},library", base.0);
    sh(dir, &["update-index", "--add", "--cacheinfo", &link]);
    sh(dir, &["commit", "-qm", "Add library"]);
    let head = git.head().unwrap();
    let page = changes(&git, &head, CredentialFiles::Withheld);
    let expected = format!("Subproject commit {}", base.0);
    assert_eq!(
        lines(&page.files[0]),
        [(LineKind::Added, expected.as_str())]
    );
}

#[test]
fn a_rename_into_a_folder_with_the_original_name_keeps_its_patch() {
    let (dir, git) = repository();
    let dir = dir.path();
    let text = "unchanged line\n".repeat(20);
    commit(dir, &[("tool", &text)], "Before");
    std::fs::remove_file(dir.join("tool")).unwrap();
    let head = commit(
        dir,
        &[
            ("tool/run", &format!("{text}new line\n")),
            ("tool/private.env", "other\n"),
        ],
        "Move tool",
    );
    let page = changes(&git, &head, CredentialFiles::Withheld);
    let moved = page.files.iter().find(|f| f.path == "tool/run").unwrap();
    assert_eq!(moved.old_path.as_deref(), Some("tool"));
    assert!(lines(moved).contains(&(LineKind::Added, "new line")));
}
