mod common;

use common::*;
use std::fs;
use std::process::Command;
use x100_core::run::{Failure, LeaseState};
use x100_core::thread::ItemBody;

const SCRIPT: &str = r#"
[harness]
name="fake-repair"
[[model]]
model="fake-one"
context_window=200000
cache_lifetime_secs=604800
efforts=["low","medium","high","max"]
price={input=1.0,output=5.0}
[[turn]]
when={input_contains="Form the team"}
steps=[
 {call={form_team={leads=[{role="Tech",charter="Build.",effort={min="low",max="high"},budget=10000000}]}}},
]
[[turn]]
when={input_contains="Delegate the check"}
steps=[
 {call={delegate={to={child="{{input:Tech id}}"},task={new={title="Check",ask="Inspect the checkout.",attachments=[]}},effort="medium"}},save="check"},
 {call={wait={task="{{input:Current task}}",on={report="{{check.task}}"},progress={note="Waiting for the checkout check."}}}}
]
[[turn]]
when={start_pack_contains="ROLE: Tech",input_contains="refs/heads/saved-topic"}
steps=[{text="Received the checkout repair note."}]
[[turn]]
when={start_pack_contains="ROLE: Tech",input_contains="A task for you: Check"}
steps=[{run="sleep 600"}]
"#;

#[tokio::test(flavor = "multi_thread")]
async fn cold_connection_receives_the_unresolved_head_note_and_keeps_its_work() {
    let mut w = World::new(Setup::new(SCRIPT)).await;
    w.say("Form the team").await;
    w.until("Tech joins", |s| s.agents().any(|a| a.role == "Tech"))
        .await;
    let agent = w.agent("Tech");
    w.send(&format!("Delegate the check\nTech id: {agent}"))
        .await;
    w.until("Tech's connection is on the check", |s| {
        s.leases().any(|d| {
            d.lease.agent == agent && d.lease.task.is_some() && d.state == LeaseState::Running
        })
    })
    .await;
    let s = w.state();
    let task = s.tasks().find(|t| t.task.title == "Check").unwrap().task.id;
    let branch = format!("x100/{agent}-{task}");
    let git = x100_store::Git::new(w.project_dir());
    let work = git.task_worktree_path(agent, task);
    let head = git.resolve(&branch).unwrap();
    let topic = "refs/heads/saved-topic";
    assert!(
        Command::new("git")
            .arg("-C")
            .arg(&work)
            .args(["symbolic-ref", "HEAD", topic])
            .status()
            .unwrap()
            .success()
    );
    fs::write(work.join("pending"), b"uncommitted").unwrap();
    w.restart().await;
    let received = || {
        w.store.threads.read_agent(agent, None, 1000).unwrap().into_iter().any(|(_, e)| {
            matches!(e.body, ItemBody::Text { text } if text.contains("Received the checkout repair note."))
        })
    };
    w.until(
        "the cold connection receives the repair note or fails to start",
        |s| {
            received()
                || s.leases()
                    .any(|d| d.lease.agent == agent && matches!(&d.state, LeaseState::Failed(f) if !matches!(f, Failure::DaemonRestarted)))
        },
    )
    .await;
    assert!(received(), "{}", w.summary());
    assert_eq!(git.resolve(&branch).unwrap(), head);
    assert_eq!(fs::read(work.join("pending")).unwrap(), b"uncommitted");
    assert_eq!(git.current_branch(&work).unwrap(), "saved-topic");
    w.finish().await;
}
