//! A project is initialized before its team is formed: the fold refuses a lead until then, an
//! import (a folder that held files) is initialized only once its BRD, PRD and ADD hold a
//! specification each, and a project on an empty folder is a new one. A log that predates the rule
//! keeps its team as it stands.

use x100_core::action::AskMeAbout;
use x100_core::agent::{Agent, Position};
use x100_core::appearance::Appearance;
use x100_core::effort::EffortRange;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::{Corrupt, ProjectState};
use x100_core::git::CommitId;
use x100_core::id::AgentId;
use x100_core::money::{Money, Percent};
use x100_core::party::Actor;
use x100_core::project::{Added, Identity, Opened, Settings};
use x100_core::spec::{SpecKind, SpecRevision, SpecStatus};
use x100_core::time::Timestamp;

const CEO: AgentId = AgentId::from_u128(1);
const LEAD: AgentId = AgentId::from_u128(2);

fn created() -> ProjectEvent {
    ProjectEvent::Created {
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
            reflection: Default::default(),
            allowed: Default::default(),
        },
    }
}

fn set_up() -> ProjectEvent {
    ProjectEvent::SetUp(Identity {
        name: "Shop".into(),
        intent: "A waitlist page for a plant shop.".into(),
    })
}

fn opened(held: bool) -> Vec<ProjectEvent> {
    vec![
        ProjectEvent::CodeDirSet {
            dir: "/home/b/shop".into(),
        },
        ProjectEvent::Opened(Opened {
            branch: "main".into(),
            head: CommitId("0123abcd".into()),
            branches: 1,
            remotes: Vec::new(),
            added: vec![Added::Excluded],
            held,
        }),
    ]
}

fn spec(kind: SpecKind) -> ProjectEvent {
    ProjectEvent::SpecWritten(SpecRevision {
        kind,
        author: CEO,
        revision: 1,
        status: SpecStatus::Draft,
        body: "- The shop takes sign-ups.\n".into(),
    })
}

fn lead() -> ProjectEvent {
    ProjectEvent::AgentAdded(Agent {
        id: LEAD,
        role: "Tech".into(),
        charter: "Build it.".into(),
        position: Position::Lead {
            effort: EffortRange::FULL,
            budget: Money::from_dollars(10),
        },
        appearance: Appearance::default(),
        driver: None,
        max_concurrency: 1,
    })
}

/// Folds `events` one after another, stopping at the first the fold refuses.
fn fold(events: Vec<ProjectEvent>) -> Result<ProjectState, Corrupt> {
    let mut state = ProjectState::default();
    append(&mut state, events)?;
    Ok(state)
}

fn append(state: &mut ProjectState, events: Vec<ProjectEvent>) -> Result<(), Corrupt> {
    for event in events {
        let seq = Seq(state.seq().map_or(1, |s| s.0 + 1));
        let envelope = Envelope {
            seq,
            at: Timestamp::from_millis(1_000 + seq.0),
            by: Actor::Agent(CEO),
            event,
        };
        state.apply(&envelope).map_err(|e| e.cause)?;
    }
    Ok(())
}

fn initialized(state: &ProjectState) -> bool {
    state.project().unwrap().is_initialized()
}

#[test]
fn a_new_project_refuses_a_lead_until_it_is_initialized_and_takes_one_after() {
    let mut state = fold(vec![created(), ProjectEvent::InitializationRequired]).unwrap();
    assert!(!initialized(&state));
    assert_eq!(
        fold(vec![
            created(),
            ProjectEvent::InitializationRequired,
            lead()
        ])
        .unwrap_err(),
        Corrupt::NotInitialized
    );
    append(&mut state, vec![set_up()]).unwrap();
    assert_eq!(
        fold(vec![
            created(),
            ProjectEvent::InitializationRequired,
            set_up(),
            lead()
        ])
        .unwrap_err(),
        Corrupt::NotInitialized,
        "a name and an intent alone do not initialize it"
    );

    append(&mut state, vec![ProjectEvent::ProjectInitialized]).unwrap();
    assert!(initialized(&state));
    append(&mut state, vec![lead()]).unwrap();
    assert!(
        state
            .project()
            .unwrap()
            .team
            .members()
            .any(|(m, _)| m == LEAD)
    );
}

#[test]
fn a_project_is_not_initialized_before_it_has_a_name_and_intent() {
    let err = fold(vec![
        created(),
        ProjectEvent::InitializationRequired,
        ProjectEvent::ProjectInitialized,
    ])
    .unwrap_err();
    assert!(
        matches!(&err, Corrupt::NotReadyToInitialize(why) if why.contains("no name and intent")),
        "{err}"
    );
}

#[test]
fn an_import_is_initialized_only_once_its_brd_prd_and_add_hold_a_specification() {
    let mut events = vec![created(), ProjectEvent::InitializationRequired];
    events.extend(opened(true));
    events.push(set_up());
    let mut state = fold(events).unwrap();
    assert!(state.project().unwrap().imported);
    assert_eq!(
        state.initialization_missing(),
        vec![
            "the BRD has no specifications yet",
            "the PRD has no specifications yet",
            "the ADD has no specifications yet",
        ]
    );

    append(&mut state, vec![spec(SpecKind::Brd), spec(SpecKind::Prd)]).unwrap();
    assert_eq!(
        state.initialization_missing(),
        vec!["the ADD has no specifications yet"]
    );
    let mut early = state.clone();
    let err = append(&mut early, vec![ProjectEvent::ProjectInitialized]).unwrap_err();
    assert_eq!(
        err,
        Corrupt::NotReadyToInitialize("the ADD has no specifications yet".into())
    );

    append(
        &mut state,
        vec![
            spec(SpecKind::Add),
            ProjectEvent::ProjectInitialized,
            lead(),
        ],
    )
    .unwrap();
    assert!(initialized(&state));
}

#[test]
fn a_project_on_an_empty_folder_is_new_and_needs_no_specifications() {
    let mut events = vec![created(), ProjectEvent::InitializationRequired];
    events.extend(opened(false));
    events.push(set_up());
    let mut state = fold(events).unwrap();
    assert!(!state.project().unwrap().imported);
    assert!(state.initialization_missing().is_empty());
    append(&mut state, vec![ProjectEvent::ProjectInitialized, lead()]).unwrap();
}

#[test]
fn a_second_initialization_is_refused_by_the_fold() {
    let mut state = fold(vec![
        created(),
        ProjectEvent::InitializationRequired,
        set_up(),
        ProjectEvent::ProjectInitialized,
    ])
    .unwrap();
    assert_eq!(
        append(&mut state, vec![ProjectEvent::ProjectInitialized]).unwrap_err(),
        Corrupt::AlreadyInitialized
    );
}

#[test]
fn a_log_without_the_marker_predates_initialization_and_keeps_its_team() {
    let mut events = vec![created()];
    events.extend(opened(true));
    events.extend([set_up(), lead()]);
    let state = fold(events).unwrap();
    assert!(initialized(&state));
    assert!(
        state
            .project()
            .unwrap()
            .team
            .members()
            .any(|(m, _)| m == LEAD)
    );
}
