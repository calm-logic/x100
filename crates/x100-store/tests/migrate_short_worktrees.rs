//! `scripts/migrate-short-worktrees.sh` moves worktrees named by whole ids to the short names
//! this build uses, with what is uncommitted in them, their private git stores' record and
//! Claude Code's stored sessions. Deleted with the script once the builder has run it.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use x100_core::id::{AgentId, TaskId};
use x100_store::Git;

fn script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/migrate-short-worktrees.sh")
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

/// Claude Code's folder for a working directory.
fn key(path: &Path) -> String {
    path.display()
        .to_string()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

fn migrate(data: &Path, project: &Path) -> Output {
    let out = Command::new("bash")
        .arg(script())
        .arg("--data")
        .arg(data)
        .arg(project)
        .env_remove("X100_DATA_DIR")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

#[test]
fn old_named_worktrees_move_to_the_short_names_with_their_work_stores_and_sessions() {
    let base = tempfile::tempdir().unwrap();
    let project = base.path().join("todo");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("README"), "a project\n").unwrap();
    let store = Git::new(&project);
    store.prepare().unwrap();
    let agent: AgentId = "agt_01M8GC7X5D657SWNXCJSSGYKTV".parse().unwrap();
    let task: TaskId = "tsk_01M8SEQPJ92MDE3N8FPM05ERA8".parse().unwrap();

    // Worktrees as an earlier build made them: named by whole ids.
    let worktrees = project.join(".x100/worktrees");
    let old_task = worktrees.join(format!("{agent}-{task}"));
    let old_own = worktrees.join(agent.to_string());
    let task_branch = format!("x100/{agent}-{task}");
    git(
        &project,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            &task_branch,
            old_task.to_str().unwrap(),
            "main",
        ],
    );
    git(
        &project,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            &format!("x100/{agent}"),
            old_own.to_str().unwrap(),
            "main",
        ],
    );
    // Uncommitted work: a new file, one staged, and a change to a tracked one.
    std::fs::write(old_task.join("begun.txt"), "half done\n").unwrap();
    std::fs::write(old_task.join("staged.txt"), "staged\n").unwrap();
    git(&old_task, &["add", "staged.txt"]);
    std::fs::write(old_task.join("README"), "a project, changed\n").unwrap();
    // The private store a sandbox of the worktree had.
    store.private_for(&old_task, &task_branch).unwrap();
    // A sandboxed Claude Code driver's stored session, and another worktree's that stays.
    let data = base.path().join("data");
    let sessions = data.join("sb/xcjssgyktv-8fpm05era8/home/d/x100-sessions/hrn_1/projects");
    let old_session = sessions.join(key(&old_task));
    std::fs::create_dir_all(&old_session).unwrap();
    std::fs::write(old_session.join("s1.jsonl"), "{}\n").unwrap();
    let elsewhere = sessions.join(key(&base.path().join("other/.x100/worktrees/x")));
    std::fs::create_dir_all(&elsewhere).unwrap();
    // A folder there that is not an old worktree.
    std::fs::create_dir_all(worktrees.join("notes")).unwrap();

    let out = migrate(&data, &project);
    let said = String::from_utf8_lossy(&out.stdout);
    print!("{said}");

    let new_task = store.task_worktree_path(agent, task);
    let new_own = store.worktree_path(agent);
    assert_eq!(new_task, worktrees.join("xcjssgyktv-8fpm05era8"));
    assert!(!old_task.exists() && !old_own.exists());
    assert!(new_own.join("README").exists());
    // The work is there and git knows the worktree by its new path.
    assert_eq!(
        std::fs::read_to_string(new_task.join("begun.txt")).unwrap(),
        "half done\n"
    );
    assert_eq!(
        git(&new_task, &["diff", "--cached", "--name-only"]),
        "staged.txt\n"
    );
    assert_eq!(git(&new_task, &["diff", "--name-only"]), "README\n");
    assert_eq!(
        git(&new_task, &["symbolic-ref", "--short", "HEAD"]).trim(),
        task_branch
    );
    let listed = git(&project, &["worktree", "list", "--porcelain"]);
    assert!(
        listed.contains(&format!("worktree {}\n", new_task.display())),
        "{listed}"
    );
    assert!(
        !listed.contains(&old_task.display().to_string()),
        "{listed}"
    );
    // The private store names the new path, and the daemon's commit of the worktree finds it and
    // carries the work onto the branch.
    let records: Vec<String> = std::fs::read_dir(project.join(".x100/git"))
        .unwrap()
        .flatten()
        .filter_map(|e| std::fs::read_to_string(e.path().join("worktree")).ok())
        .collect();
    assert_eq!(records, vec![new_task.display().to_string()]);
    store
        .commit(&new_task, "x100: work")
        .unwrap()
        .expect("a commit");
    let files = git(&project, &["ls-tree", "--name-only", &task_branch]);
    assert!(
        files.contains("begun.txt") && files.contains("staged.txt"),
        "{files}"
    );
    // Claude Code finds the session under the new working directory.
    assert!(sessions.join(key(&new_task)).join("s1.jsonl").exists());
    assert!(!old_session.exists());
    assert!(elsewhere.exists() && worktrees.join("notes").exists());
    assert!(said.ends_with("4 moved\n"), "{said}");

    // A second run finds nothing to move.
    let again = migrate(&data, &project);
    assert_eq!(String::from_utf8_lossy(&again.stdout), "0 moved\n");
    assert!(new_task.join("begun.txt").exists());
}

#[test]
fn a_running_daemon_is_not_migrated_under() {
    let base = tempfile::tempdir().unwrap();
    let project = base.path().join("todo");
    std::fs::create_dir_all(project.join(".x100/worktrees")).unwrap();
    let data = base.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    // A process named as the daemon is.
    let bin = base.path().join("x100d");
    std::os::unix::fs::symlink("/bin/sleep", &bin).unwrap();
    let mut daemon = Command::new(&bin).arg("30").spawn().unwrap();
    std::fs::write(data.join("x100d.pid"), daemon.id().to_string()).unwrap();
    let out = Command::new("bash")
        .arg(script())
        .arg("--data")
        .arg(&data)
        .arg(&project)
        .output()
        .unwrap();
    daemon.kill().unwrap();
    daemon.wait().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("is running"));
}
