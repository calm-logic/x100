//! Worktrees are named short enough that a test's Unix socket under one fits.

use std::path::Path;

use x100_core::id::{AgentId, TaskId};
use x100_store::git::{TEST_SOCKET, socket_room};
use x100_store::{Git, short_id};

/// Ids as a daemon makes them, from a live project's log.
fn ids() -> (AgentId, TaskId) {
    (
        "agt_01M8GC7X5D657SWNXCJSSGYKTV".parse().unwrap(),
        "tsk_01M8SEQPJ92MDE3N8FPM05ERA8".parse().unwrap(),
    )
}

/// A project in the default projects root (`~/x100/<name>`) of a builder with an ordinary user
/// name: 30 bytes.
const PROJECT: &str = "/home/alexandra/x100/todo-app2";

#[test]
fn a_tests_socket_under_a_workers_task_worktree_fits_in_a_sockets_path() {
    assert_eq!(PROJECT.len(), 30);
    let (agent, task) = ids();
    let git = Git::new(PROJECT);
    for worktree in [
        git.task_worktree_path(agent, task),
        git.worktree_path(agent),
    ] {
        let socket = worktree.join(TEST_SOCKET);
        // Linux's `sun_path` holds 108 bytes, the closing NUL among them.
        assert!(
            socket.as_os_str().len() < 108,
            "{} is {} bytes",
            socket.display(),
            socket.as_os_str().len()
        );
    }
}

#[test]
fn worktrees_are_named_by_the_last_ten_characters_of_their_ids() {
    let (agent, task) = ids();
    let git = Git::new(PROJECT);
    let base = Path::new(PROJECT).join(".x100/worktrees");
    assert_eq!(git.worktree_path(agent), base.join("xcjssgyktv"));
    assert_eq!(
        git.task_worktree_path(agent, task),
        base.join("xcjssgyktv-8fpm05era8")
    );
    assert_eq!(short_id(agent), "xcjssgyktv");
}

#[test]
fn an_agents_worktrees_are_its_own_and_its_tasks() {
    let dir = tempfile::tempdir().unwrap();
    let git = Git::new(dir.path());
    let (agent, task) = ids();
    let other: AgentId = "agt_01M8GC7X5D657SWNXCJSSGYKTW".parse().unwrap();
    for path in [
        git.worktree_path(agent),
        git.task_worktree_path(agent, task),
        git.worktree_path(other),
        git.task_worktree_path(other, task),
    ] {
        std::fs::create_dir_all(path).unwrap();
    }
    assert_eq!(
        git.worktrees_of(agent),
        vec![
            git.worktree_path(agent),
            git.task_worktree_path(agent, task)
        ]
    );
}

#[test]
fn a_worktree_too_deep_for_a_tests_socket_is_said_and_one_that_is_not_is_not() {
    let (agent, task) = ids();
    // 100 bytes, under macOS's 103 as well as Linux's 107.
    let short = Git::new("/home/alex/x100/todo-app").task_worktree_path(agent, task);
    assert_eq!(short.join(TEST_SOCKET).as_os_str().len(), 100);
    assert_eq!(socket_room(&short), None);
    let deep =
        Git::new("/home/alexandra/Documents/clients/acme/todo-app").task_worktree_path(agent, task);
    let said = socket_room(&deep).expect("a deep worktree is said");
    assert!(said.contains(&deep.display().to_string()), "{said}");
    assert!(said.contains("/tmp"), "{said}");
}
