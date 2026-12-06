mod common;

use common::*;
use x100_core::agent::AgentState;
use x100_core::event::ProjectEvent;
use x100_core::file::{ContentHash, FileRef};
use x100_core::id::FileId;
use x100_core::party::{Actor, Party};

const SCRIPT: &str = r#"
[harness]
name = "fake-beginning"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "hi there" }
steps = [{ call = { message = { to = "builder", body = "Hello!", attachments = [], in_reply_to = "{{input:Message}}" } } }]
"#;

/// A file the builder uploaded, as the daemon's upload records it.
fn upload(w: &World) -> FileId {
    let file = FileId::from_u128(77);
    let added = ProjectEvent::FileAdded(FileRef {
        id: file,
        name: "sketch.png".into(),
        media_type: "image/png".into(),
        size: 3,
        hash: ContentHash("sha256:sketch".into()),
        added_by: Party::Builder,
        attached_to: None,
        evidence: None,
    });
    w.store.log.append(Actor::Builder, added).unwrap();
    file
}

#[tokio::test(flavor = "multi_thread")]
async fn a_greeting_on_an_existing_folder_is_answered_from_its_worktree() {
    let w = World::new(Setup {
        start: Start::Existing,
        ..Setup::new(SCRIPT)
    })
    .await;
    assert_eq!(w.state().drivers().count(), 0);
    let sketch = upload(&w);
    let message = w.say_with("hi there", vec![sketch]).await;
    w.settle().await;
    let state = w.state();
    let existing = w.dir.path().join("existing");
    assert_eq!(
        state.project().unwrap().code_dir.as_deref(),
        Some(existing.as_path())
    );
    assert!(
        x100_store::Git::new(&existing)
            .worktree_path(w.ceo)
            .join("README.md")
            .is_file()
    );
    assert_eq!(
        state.message(message).unwrap().message.attachments,
        [sketch]
    );
    assert!(
        state
            .messages()
            .any(|m| m.message.in_reply_to == Some(message) && m.message.body == "Hello!")
    );
    assert_eq!(state.tasks().count(), 0);
    assert_eq!(state.agent(w.ceo).unwrap().state, AgentState::Idle);
    w.finish().await;
}
