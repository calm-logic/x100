//! Whole-document curation must keep the records the chief curated individually.

use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::ProjectState;
use x100_core::id::{SpecDocId, SpecId};
use x100_core::party::Actor;
use x100_core::spec::{SpecKind, SpecRevision, SpecStatus};
use x100_core::testing::fernleaf;

const BODY: &str = "- BRD-1 The builder controls the team.\n- BRD-2 The daemon owns state.\n";

fn write(revision: u32, body: &str) -> ProjectEvent {
    ProjectEvent::SpecWritten(SpecRevision {
        kind: SpecKind::Brd,
        author: fernleaf().ceo,
        revision,
        status: SpecStatus::Draft,
        body: body.into(),
    })
}

fn push(state: &mut ProjectState, event: ProjectEvent) {
    let f = fernleaf();
    state
        .apply(&Envelope {
            seq: Seq(state.seq().unwrap().0 + 1),
            at: f.log.last().unwrap().at,
            by: Actor::Agent(f.ceo),
            event,
        })
        .unwrap();
}

fn scene() -> ProjectState {
    let mut state = ProjectState::fold(&fernleaf().log).unwrap();
    push(&mut state, write(2, BODY));
    state
}

fn item(state: &ProjectState, code: &str) -> SpecId {
    state
        .specs_in_doc(SpecDocId::legacy(SpecKind::Brd))
        .into_iter()
        .find(|s| s.spec.code.as_deref() == Some(code))
        .unwrap()
        .spec
        .id
}

#[test]
fn a_document_rewrite_keeps_curated_titles_and_unstated_item_metadata() {
    let mut state = scene();
    let doc_id = SpecDocId::legacy(SpecKind::Brd);
    let mut doc = state.spec_doc(doc_id).unwrap().doc.clone();
    doc.title = "Our business requirements".into();
    doc.description = "The owner's requirements".into();
    push(&mut state, ProjectEvent::SpecDocumentWritten(doc.clone()));
    let id = item(&state, "BRD-1");
    let mut spec = state.spec_entity(id).unwrap().spec.clone();
    spec.title = "Builder control".into();
    spec.category = "Organisation".into();
    spec.subcategory = Some("Authority".into());
    spec.status = SpecStatus::Approved;
    push(&mut state, ProjectEvent::SpecificationWritten(spec.clone()));

    push(
        &mut state,
        write(3, "- BRD-1 The builder controls its team.\n"),
    );
    let found_doc = &state.spec_doc(doc_id).unwrap().doc;
    assert_eq!(found_doc.title, doc.title);
    assert_eq!(found_doc.description, doc.description);
    let found = &state.spec_entity(id).unwrap().spec;
    assert_eq!(found.title, spec.title);
    assert_eq!(found.category, spec.category);
    assert_eq!(found.subcategory, spec.subcategory);
    assert_eq!(found.status, spec.status);
    assert!(
        found.body.contains("its team"),
        "the rewrite updates the body"
    );
}

#[test]
fn a_deleted_spec_stays_deleted_through_rewrites_and_a_snapshot() {
    let mut state = scene();
    let id = item(&state, "BRD-2");
    push(&mut state, ProjectEvent::SpecificationRemoved { spec: id });
    push(&mut state, write(3, BODY));
    assert!(
        state.spec_entity(id).is_none(),
        "a rewrite cannot revive it"
    );
    push(
        &mut state,
        write(4, "- BRD-1 The builder controls the team.\n"),
    );
    state = serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
    push(&mut state, write(5, BODY));
    assert!(
        state.spec_entity(id).is_none(),
        "omitting then restoring its text cannot revive it"
    );
}

#[test]
fn a_rewrite_matches_individually_written_specs_by_code_and_keeps_their_ids() {
    let mut state = scene();
    let mut spec = state
        .spec_entity(item(&state, "BRD-1"))
        .unwrap()
        .spec
        .clone();
    spec.id = SpecId::from_u128(12345);
    spec.code = Some("BRD-900".into());
    spec.title = "A separately curated requirement".into();
    push(&mut state, ProjectEvent::SpecificationWritten(spec.clone()));
    push(
        &mut state,
        write(3, "- BRD-900 The builder can stop its team.\n"),
    );
    let matches: Vec<_> = state
        .specs_in_doc(spec.doc)
        .into_iter()
        .filter(|s| s.spec.code == spec.code)
        .collect();
    assert_eq!(matches.len(), 1, "one specification per code");
    assert_eq!(matches[0].spec.id, spec.id);
    assert_eq!(matches[0].spec.title, spec.title);

    push(
        &mut state,
        ProjectEvent::SpecificationRemoved { spec: spec.id },
    );
    push(
        &mut state,
        write(4, "- BRD-900 The builder can stop its team.\n"),
    );
    assert!(
        state
            .specs_in_doc(spec.doc)
            .into_iter()
            .all(|s| s.spec.code != spec.code)
    );
}
