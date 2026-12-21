use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use x100_core::id::AgentId;
use x100_store::git::{Git, Layout, MergeOutcome, Private};

fn git_in(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=agent", "-c", "user.email=a@x100"])
        .args(args)
        .output()
        .unwrap()
}

fn sh(dir: &Path, args: &[&str]) -> String {
    let o = git_in(dir, args);
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_owned()
}

fn write(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
}

fn project() -> (tempfile::TempDir, Git) {
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join("README.md"), "readme\n");
    write(&dir.path().join("src/main.rs"), "fn main() {}\n");
    let git = Git::new(dir.path());
    git.prepare().unwrap();
    (dir, git)
}

fn in_place(git: &Git, n: u128) -> (AgentId, String, PathBuf, Private) {
    let agent = AgentId::from_u128(n);
    let branch = format!("x100/{agent}");
    let wt = git.create_worktree(agent, &branch, "main").unwrap();
    let p = git.private_in_place(&wt, &branch).unwrap();
    (agent, branch, wt, p)
}

fn repository_admin_of(git: &Git, wt: &Path) -> PathBuf {
    let admins = git.project_dir().join(".git/worktrees");
    let wanted = wt.join(".git").canonicalize().unwrap();
    fs::read_dir(admins)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|a| {
            let g = fs::read_to_string(a.join("gitdir")).unwrap();
            Path::new(g.trim()).canonicalize().ok().as_ref() == Some(&wanted)
        })
        .unwrap()
}

fn has(git: &Git, object: &str) -> bool {
    git_in(git.project_dir(), &["cat-file", "-e", object])
        .status
        .success()
}

#[test]
fn an_in_place_worktree_names_its_private_store_on_disk() {
    let (_dir, git) = project();
    let (_, branch, wt, p) = in_place(&git, 1);
    assert_eq!(p.layout, Layout::InPlace);
    let admin = p.admin.clone().unwrap();
    assert_eq!(
        fs::read_to_string(wt.join(".git")).unwrap(),
        format!("gitdir: {}\n", admin.display())
    );
    assert_eq!(
        sh(
            &wt,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"]
        ),
        p.common.canonicalize().unwrap().display().to_string()
    );
    assert_eq!(
        sh(&wt, &["symbolic-ref", "HEAD"]),
        format!("refs/heads/{branch}")
    );
    assert_eq!(
        fs::read_to_string(admin.join("config.worktree")).unwrap(),
        ""
    );
    assert_eq!(
        fs::read_to_string(p.info.join("alternates"))
            .unwrap()
            .trim(),
        p.repository_objects.display().to_string()
    );
    assert_eq!(
        sh(&wt, &["rev-parse", "refs/remotes/main"]),
        sh(git.project_dir(), &["rev-parse", "main"])
    );
    let config = fs::read_to_string(p.common.join("config")).unwrap();
    assert!(config.contains("[gc]\n\tauto = 0"), "{config}");
}

#[test]
fn a_commit_made_in_place_is_taken_only_through_the_daemon() {
    let (_dir, git) = project();
    let (_, branch, wt, _) = in_place(&git, 2);
    write(&wt.join("feature.txt"), "from the agent\n");
    sh(&wt, &["add", "feature.txt"]);
    sh(&wt, &["commit", "-qm", "agent"]);
    let tip = sh(&wt, &["rev-parse", "HEAD"]);
    assert!(!has(&git, &tip), "the repository does not have it yet");
    assert_ne!(
        sh(git.project_dir(), &["rev-parse", &branch]),
        tip,
        "the repository's branch has not moved"
    );
    assert_eq!(git.resolve(&branch).unwrap().0, tip);
    assert!(has(&git, &tip));
}

#[test]
fn the_daemon_sees_an_in_place_worktree_as_it_does_on_linux() {
    let (_dir, git) = project();
    let (agent, branch, wt, p) = in_place(&git, 3);
    write(&wt.join("daemon.txt"), "committed by the daemon\n");
    let commit = git.commit(&wt, "daemon").unwrap().unwrap();
    assert_eq!(
        sh(git.project_dir(), &["rev-parse", &branch]),
        commit.0,
        "the daemon's commit moved the repository's branch at once"
    );
    git.resolve("main").unwrap();
    assert_eq!(
        sh(&wt, &["rev-parse", "HEAD"]),
        commit.0,
        "and the agent sees it"
    );

    write(&git.project_dir().join("later.txt"), "later\n");
    sh(git.project_dir(), &["add", "-A"]);
    sh(git.project_dir(), &["commit", "-qm", "later"]);
    let MergeOutcome::Merged { commit: merged } = git.merge(&wt, "main").unwrap() else {
        panic!("main was not merged");
    };
    assert_eq!(sh(git.project_dir(), &["rev-parse", &branch]), merged.0);

    write(&wt.join("saved.txt"), "saved\n");
    let checkpoint = git.checkpoint(&wt, "saved").unwrap();
    assert!(
        has(&git, &checkpoint.0),
        "the checkpoint is in the repository"
    );

    git.remove_worktree(agent).unwrap();
    assert!(!wt.exists());
    assert!(!p.common.exists());
}

#[test]
fn work_staged_in_place_survives_forgetting_the_store() {
    let (_dir, git) = project();
    let (_, branch, wt, p) = in_place(&git, 4);
    write(&wt.join("staged.txt"), "staged by the agent\n");
    sh(&wt, &["add", "staged.txt"]);
    let blob = sh(&wt, &["rev-parse", ":staged.txt"]);
    git.forget_private(&wt);
    assert!(!p.common.exists());
    let repository = repository_admin_of(&git, &wt);
    assert_eq!(
        fs::read_to_string(wt.join(".git")).unwrap(),
        format!("gitdir: {}\n", repository.display())
    );
    assert_eq!(sh(&wt, &["rev-parse", ":staged.txt"]), blob);
    assert!(has(&git, &blob), "the staged object came along");
    assert_eq!(
        sh(&wt, &["symbolic-ref", "HEAD"]),
        format!("refs/heads/{branch}")
    );
}

#[test]
fn a_bound_store_takes_back_a_worktree_that_was_in_place() {
    let (_dir, git) = project();
    let (_, branch, wt, _) = in_place(&git, 5);
    let p = git.private_for(&wt, &branch).unwrap();
    assert_eq!(p.layout, Layout::Bound);
    let repository = repository_admin_of(&git, &wt);
    assert_eq!(
        fs::read_to_string(wt.join(".git")).unwrap(),
        format!("gitdir: {}\n", repository.display())
    );
    assert_eq!(
        sh(&wt, &["symbolic-ref", "HEAD"]),
        format!("refs/heads/{branch}")
    );
}

#[test]
fn a_daemon_merge_waits_for_one_the_agent_has_in_progress() {
    let (_dir, git) = project();
    let (_, _, wt, p) = in_place(&git, 6);
    let head = sh(&wt, &["rev-parse", "HEAD"]);
    write(
        &p.admin.clone().unwrap().join("MERGE_HEAD"),
        &format!("{head}\n"),
    );
    let refused = git.merge(&wt, "main").unwrap_err().to_string();
    assert!(refused.contains("MERGE_HEAD"), "{refused}");
    assert!(
        p.admin.unwrap().join("MERGE_HEAD").exists(),
        "it was left alone"
    );
}

#[test]
fn the_index_keeps_its_time_when_it_moves_between_admin_directories() {
    let (_dir, git) = project();
    let agent = AgentId::from_u128(7);
    let branch = format!("x100/{agent}");
    let wt = git.create_worktree(agent, &branch, "main").unwrap();
    let repository = repository_admin_of(&git, &wt);
    let modified = |p: &Path| fs::metadata(p).unwrap().modified().unwrap();
    let was = modified(&repository.join("index"));
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let p = git.private_in_place(&wt, &branch).unwrap();
    let admin = p.admin.unwrap();
    assert_eq!(modified(&admin.join("index")), was);
    write(&wt.join("README.md"), "change\n");
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let staged = modified(&admin.join("index"));
    git.forget_private(&wt);
    assert_eq!(modified(&repository.join("index")), staged);
}

#[test]
fn a_daemon_commit_waits_for_a_merge_the_agent_has_in_progress() {
    let (_dir, git) = project();
    let (_, branch, wt, p) = in_place(&git, 9);
    let before = git.resolve(&branch).unwrap();
    let head = sh(&wt, &["rev-parse", "HEAD"]);
    write(
        &p.admin.clone().unwrap().join("MERGE_HEAD"),
        &format!("{head}\n"),
    );
    write(&wt.join("feature.txt"), "x\n");
    let refused = git.commit(&wt, "report").unwrap_err().to_string();
    assert!(refused.contains("git merge --abort"), "{refused}");
    assert_eq!(
        git.resolve(&branch).unwrap(),
        before,
        "nothing was committed"
    );
    assert!(
        p.admin.unwrap().join("MERGE_HEAD").exists(),
        "it was left alone"
    );
}
