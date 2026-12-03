//! A project's identity, its recorded code directory and later renames.

use std::path::Path;

use x100_core::action::AskMeAbout;
use x100_core::effort::EffortRange;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::{Corrupt, ProjectPart, ProjectState};
use x100_core::id::{AgentId, MessageId};
use x100_core::message::{Message, Route};
use x100_core::money::{Money, Percent};
use x100_core::party::Actor;
use x100_core::project::{Identity, Settings};
use x100_core::time::Timestamp;

const CEO: AgentId = AgentId::from_u128(1);

fn created() -> ProjectEvent {
    ProjectEvent::Created {
        name: "Fernleaf".into(),
        ceo: CEO,
        charter: "Own the outcome.".into(),
        effort: EffortRange::FULL,
        settings: Settings {
            ask_me_about: AskMeAbout::HighRiskOnly,
            budget: Money::from_dollars(50),
            lab_share: Percent::new(10).unwrap(),
            review: Default::default(),
            sandbox: Default::default(),
            trial_before_commit: false,
            remote_repo: false,
            after_merge: None,
            reflection: Default::default(),
            allowed: Default::default(),
        },
    }
}

fn identity(name: &str) -> Identity {
    Identity {
        name: name.into(),
        intent: "A waitlist page for a plant shop.".into(),
    }
}

/// Folds `events` one after another, returning the state and what the last one changed.
fn fold(events: Vec<ProjectEvent>) -> Result<(ProjectState, Vec<ProjectPart>), Corrupt> {
    let mut state = ProjectState::default();
    let mut parts = Vec::new();
    for (i, event) in events.into_iter().enumerate() {
        let envelope = Envelope {
            seq: Seq(i as u64 + 1),
            at: Timestamp::from_millis(1_000 + i as u64),
            by: Actor::Builder,
            event,
        };
        parts = state
            .apply(&envelope)
            .map_err(|e| e.cause)?
            .parts
            .into_iter()
            .collect();
    }
    Ok((state, parts))
}

#[test]
fn creation_records_the_name_and_chief_before_the_first_message() {
    let message = MessageId::from_u128(2);
    let (state, _) = fold(vec![
        created(),
        ProjectEvent::MessageSent(Message {
            id: message,
            route: Route::BuilderToCeo,
            body: "hi".into(),
            attachments: vec![],
            in_reply_to: None,
            question: None,
        }),
    ])
    .unwrap();
    let project = state.project().unwrap();
    assert_eq!(project.name(), "Fernleaf");
    assert!(project.identity.intent.is_empty());
    assert_eq!(project.ceo, CEO);
    assert_eq!(state.agent(CEO).unwrap().role, "Chief");
    assert_eq!(state.tasks().count(), 0);
    assert_eq!(state.chat().len(), 1);
}

#[test]
fn renaming_updates_the_name_and_intent_in_place() {
    let dir = "/tmp/projects/fernleaf";
    let (state, parts) = fold(vec![
        created(),
        ProjectEvent::CodeDirSet { dir: dir.into() },
        ProjectEvent::Renamed(identity("Fernleaf")),
    ])
    .unwrap();
    let project = state.project().unwrap();
    assert_eq!(project.name(), "Fernleaf");
    assert_eq!(project.identity.intent, "A waitlist page for a plant shop.");
    assert_eq!(project.code_dir.as_deref(), Some(Path::new(dir)));
    for part in [
        ProjectPart::Sidebar,
        ProjectPart::Chat,
        ProjectPart::Settings,
    ] {
        assert!(parts.contains(&part), "renaming changes {part:?}");
    }

    let (renamed, parts) = fold(vec![
        created(),
        ProjectEvent::CodeDirSet { dir: dir.into() },
        ProjectEvent::Renamed(identity("Fernleaf")),
        ProjectEvent::Renamed(identity("Fernleaf Shop")),
    ])
    .unwrap();
    let project = renamed.project().unwrap();
    assert_eq!(project.name(), "Fernleaf Shop");
    assert_eq!(project.code_dir.as_deref(), Some(Path::new(dir)));
    assert!(parts.contains(&ProjectPart::Sidebar));
}

#[test]
fn opening_records_the_existing_folder() {
    let (state, _) = fold(vec![
        created(),
        ProjectEvent::CodeDirSet {
            dir: "/home/b/shop".into(),
        },
    ])
    .unwrap();
    let project = state.project().unwrap();
    assert_eq!(project.code_dir.as_deref(), Some(Path::new("/home/b/shop")));
}

#[test]
fn a_moved_directory_is_refused() {
    let moved = fold(vec![
        created(),
        ProjectEvent::CodeDirSet { dir: "/a".into() },
        ProjectEvent::CodeDirSet { dir: "/b".into() },
    ]);
    assert_eq!(moved.unwrap_err(), Corrupt::CodeDirAlreadySet);
}
