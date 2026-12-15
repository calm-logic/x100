use std::path::Path;

use x100_core::action::AskMeAbout;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::{Corrupt, ProjectPart, ProjectState};
use x100_core::id::{AgentId, MessageId};
use x100_core::message::{Message, Route};
use x100_core::money::Money;
use x100_core::party::Actor;
use x100_core::project::{Identity, Settings};
use x100_core::time::Timestamp;

const LEAD: AgentId = AgentId::from_u128(1);

fn created() -> ProjectEvent {
    ProjectEvent::Created {
        name: "Fernleaf".into(),
        lead: LEAD,
        settings: Settings {
            ask_me_about: AskMeAbout::HighRiskOnly,
            budget: Money::from_dollars(50),

            review: Default::default(),
            sandbox: Default::default(),

            remote_repo: false,
            specs: true,
            spec_dir: "specs".into(),
            max_delegation_depth: x100_core::project::MAX_DELEGATION_DEPTH,
            max_open_children: x100_core::project::MAX_OPEN_CHILDREN,
            after_merge: None,
            reflection: Default::default(),
            allowed: Default::default(),
            effort: x100_core::effort::EffortRange::FULL,
        },
    }
}

fn identity(name: &str) -> Identity {
    Identity {
        name: name.into(),
        intent: "A waitlist page for a plant shop.".into(),
    }
}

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
            .map_err(|e| *e.cause)?
            .parts
            .into_iter()
            .collect();
    }
    Ok((state, parts))
}

#[test]
fn creation_records_the_name_and_lead_before_the_first_message() {
    let message = MessageId::from_u128(2);
    let (state, _) = fold(vec![
        created(),
        ProjectEvent::MessageSent(Message {
            id: message,
            route: Route::BuilderToLead,
            body: "hi".into(),
            attachments: vec![],
            in_reply_to: None,
            question: None,
            written: None,
        }),
    ])
    .unwrap();
    let project = state.project().unwrap();
    assert_eq!(project.name(), "Fernleaf");
    assert!(project.identity.intent.is_empty());
    assert_eq!(project.lead, LEAD);
    assert_eq!(state.agent(LEAD).unwrap().name, "Lead");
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
