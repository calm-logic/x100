//! A project is initialized before its team is formed: a lead is not admitted to the log until
//! then, an import (a folder that held files) is initialized only once its BRD, PRD and ADD hold a
//! specification each, and a project on an empty folder is a new one. The rule is checked when an
//! event is appended, never on replay, so a log from before the rule folds with its team, reads as
//! not initialized, and takes no new agent until its chief initializes it.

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
use x100_core::team::{TeamChanged, TeamStep};
use x100_core::time::Timestamp;

const CEO: AgentId = AgentId::from_u128(1);
const LEAD: AgentId = AgentId::from_u128(2);
const SECOND: AgentId = AgentId::from_u128(3);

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
            after_merge: None,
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
    ProjectEvent::AgentAdded(agent(LEAD))
}

fn agent(id: AgentId) -> Agent {
    Agent {
        id,
        role: "Tech".into(),
        charter: "Build it.".into(),
        position: Position::Lead {
            effort: EffortRange::FULL,
            budget: Money::from_dollars(10),
        },
        appearance: Appearance::default(),
        max_concurrency: 1,
    }
}

/// Appends `events` as the daemon's log does, each admitted and then applied, stopping at the
/// first refused.
fn fold(events: Vec<ProjectEvent>) -> Result<ProjectState, Corrupt> {
    let mut state = ProjectState::default();
    append(&mut state, events)?;
    Ok(state)
}

fn envelope(state: &ProjectState, event: ProjectEvent) -> Envelope<ProjectEvent> {
    let seq = Seq(state.seq().map_or(1, |s| s.0 + 1));
    Envelope {
        seq,
        at: Timestamp::from_millis(1_000 + seq.0),
        by: Actor::Agent(CEO),
        event,
    }
}

fn append(state: &mut ProjectState, events: Vec<ProjectEvent>) -> Result<(), Corrupt> {
    for event in events {
        let envelope = envelope(state, event);
        state.admit(&envelope).map_err(|e| e.cause.clone())?;
        state.apply(&envelope).map_err(|e| e.cause)?;
    }
    Ok(())
}

/// Folds a stored log as opening it does: applied only, with no admission.
fn replay(events: Vec<ProjectEvent>) -> ProjectState {
    let mut log = Vec::new();
    let mut seq = 0;
    for event in events {
        seq += 1;
        log.push(Envelope {
            seq: Seq(seq),
            at: Timestamp::from_millis(1_000 + seq),
            by: Actor::Agent(CEO),
            event,
        });
    }
    ProjectState::fold(&log).expect("a stored log folds")
}

fn initialized(state: &ProjectState) -> bool {
    state.project().unwrap().is_initialized()
}

fn in_team(state: &ProjectState, agent: AgentId) -> bool {
    state
        .project()
        .unwrap()
        .team
        .members()
        .any(|(m, _)| m == agent)
}

#[test]
fn a_new_project_refuses_a_lead_until_it_is_initialized_and_takes_one_after() {
    let mut state = fold(vec![created()]).unwrap();
    assert!(!initialized(&state));
    assert_eq!(
        fold(vec![created(), lead()]).unwrap_err(),
        Corrupt::NotInitialized
    );
    append(&mut state, vec![set_up()]).unwrap();
    assert_eq!(
        fold(vec![created(), set_up(), lead()]).unwrap_err(),
        Corrupt::NotInitialized,
        "a name and an intent alone do not initialize it"
    );

    append(&mut state, vec![ProjectEvent::ProjectInitialized]).unwrap();
    assert!(initialized(&state));
    append(&mut state, vec![lead()]).unwrap();
    assert!(in_team(&state, LEAD));
}

#[test]
fn a_project_is_not_initialized_before_it_has_a_name_and_intent() {
    let err = fold(vec![created(), ProjectEvent::ProjectInitialized]).unwrap_err();
    assert!(
        matches!(&err, Corrupt::NotReadyToInitialize(why) if why.contains("no name and intent")),
        "{err}"
    );
}

#[test]
fn an_import_is_initialized_only_once_its_brd_prd_and_add_hold_a_specification() {
    let mut events = vec![created()];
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
    let mut events = vec![created()];
    events.extend(opened(false));
    events.push(set_up());
    let mut state = fold(events).unwrap();
    assert!(!state.project().unwrap().imported);
    assert!(state.initialization_missing().is_empty());
    append(&mut state, vec![ProjectEvent::ProjectInitialized, lead()]).unwrap();
}

#[test]
fn a_second_initialization_is_refused_on_append() {
    let mut state = fold(vec![created(), set_up(), ProjectEvent::ProjectInitialized]).unwrap();
    assert_eq!(
        append(&mut state, vec![ProjectEvent::ProjectInitialized]).unwrap_err(),
        Corrupt::AlreadyInitialized
    );
}

#[test]
fn a_log_from_before_initialization_replays_with_its_team_and_reads_not_initialized() {
    // Written before the rule: a team and no `ProjectInitialized`. Appending it now is refused.
    let mut events = vec![created()];
    events.extend(opened(true));
    events.extend([set_up(), lead()]);
    assert_eq!(
        fold(events.clone()).unwrap_err(),
        Corrupt::NotInitialized,
        "a new log may not do what the old one did"
    );

    // Replayed, it folds with its team as it stands.
    let mut state = replay(events);
    assert!(in_team(&state, LEAD), "its lead is still on the team");
    assert!(!initialized(&state), "it reads as not initialized");

    // Its team takes no new agent until the chief initializes it.
    assert_eq!(
        append(&mut state, vec![ProjectEvent::AgentAdded(agent(SECOND))]).unwrap_err(),
        Corrupt::NotInitialized
    );
    assert!(!in_team(&state, SECOND));
    // Its folder held something, so it waits for its specifications first.
    assert_eq!(
        append(&mut state.clone(), vec![ProjectEvent::ProjectInitialized]).unwrap_err(),
        Corrupt::NotReadyToInitialize(
            "the BRD has no specifications yet; the PRD has no specifications yet; the ADD has no \
             specifications yet"
                .into()
        )
    );
    append(
        &mut state,
        vec![
            spec(SpecKind::Brd),
            spec(SpecKind::Prd),
            spec(SpecKind::Add),
            ProjectEvent::ProjectInitialized,
            ProjectEvent::AgentAdded(agent(SECOND)),
        ],
    )
    .unwrap();
    assert!(initialized(&state));
    assert!(in_team(&state, LEAD) && in_team(&state, SECOND));
}

#[test]
fn before_initialization_a_team_change_that_adds_no_one_is_admitted_and_one_that_adds_is_not() {
    let state = replay(vec![created(), set_up(), lead()]);
    let change = |steps| {
        ProjectEvent::TeamChanged(TeamChanged {
            action: None,
            signals: Vec::new(),
            why: String::new(),
            steps,
            reverts: None,
        })
    };
    let retire = envelope(&state, change(vec![TeamStep::Retire { agent: LEAD }]));
    assert_eq!(state.admit(&retire), Ok(()));
    let join = envelope(&state, change(vec![TeamStep::Join(agent(SECOND))]));
    assert_eq!(
        state.admit(&join).unwrap_err().cause,
        Corrupt::NotInitialized
    );
}
