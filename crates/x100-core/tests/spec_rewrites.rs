//! Whole-document curation must keep the records the chief curated individually.

use x100_core::comment::{Comment, Target};
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::ProjectState;
use x100_core::id::{CommentId, SpecDocId, SpecId};
use x100_core::party::{Actor, Party};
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

#[test]
fn a_document_rewrite_keeps_an_individually_curated_body_and_its_thread() {
    let mut state = scene();
    let id = item(&state, "BRD-1");
    let mut spec = state.spec_entity(id).unwrap().spec.clone();
    spec.title = "Builder control and acceptance".into();
    spec.body = "The builder controls the team.\n\nAcceptance:\n- Stop every worker.\n- Keep the audit trail.".into();
    push(&mut state, ProjectEvent::SpecificationWritten(spec.clone()));
    push(
        &mut state,
        ProjectEvent::Commented(Comment {
            id: CommentId::from_u128(9876),
            on: Target::Spec(id),
            by: Party::Agent(fernleaf().ceo),
            body: "Keep these acceptance criteria.".into(),
            in_reply_to: None,
            at: None,
            mentions: Vec::new(),
            evidence: Vec::new(),
            stop: false,
        }),
    );
    let thread = state.spec_entity(id).unwrap().thread.clone();
    assert_eq!(thread.len(), 1);
    push(&mut state, write(3, "- BRD-1 Short archived summary.\n"));
    let found = state.spec_entity(id).unwrap();
    assert_eq!(
        found.spec.body, spec.body,
        "a bullet cannot replace acceptance criteria"
    );
    assert_eq!(found.spec.title, spec.title);
    assert_eq!(found.thread, thread);

    state = serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
    push(&mut state, write(4, "- BRD-1 Snapshot summary.\n"));
    assert_eq!(state.spec_entity(id).unwrap().spec.body, spec.body);
    spec.body.push_str("\n- Explain every refused action.");
    spec.revision += 1;
    push(&mut state, ProjectEvent::SpecificationWritten(spec.clone()));
    assert_eq!(
        state.spec_entity(id).unwrap().spec.body,
        spec.body,
        "explicit edits still replace the body"
    );
    push(&mut state, write(5, "- BRD-1 Another short summary.\n"));
    let found = state.spec_entity(id).unwrap();
    assert_eq!(found.spec.body, spec.body);
    assert_eq!(found.spec.title, spec.title);
    assert_eq!(found.thread, thread);
}

#[test]
fn a_document_rewrite_updates_a_body_owned_by_markdown_after_a_snapshot() {
    let mut state = scene();
    let id = item(&state, "BRD-2");
    state = serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
    push(
        &mut state,
        write(3, "- BRD-2 Only the daemon writes project state.\n"),
    );
    let found = state.spec_entity(id).unwrap();
    assert_eq!(found.spec.id, id);
    assert_eq!(
        found.spec.body,
        "BRD-2 Only the daemon writes project state."
    );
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
    assert_eq!(found.body, spec.body, "an individual write owns its body");
}

#[test]
fn replay_derives_body_ownership_from_individual_spec_writes() {
    let f = fernleaf();
    let mut log = f.log.clone();
    let mut state = scene();
    let id = item(&state, "BRD-1");
    let mut spec = state.spec_entity(id).unwrap().spec.clone();
    spec.body = "Curated requirement.\n\nAcceptance: keep the full body.".into();
    let at = log.last().unwrap().at;
    for event in [
        write(2, BODY),
        ProjectEvent::SpecificationWritten(spec.clone()),
        write(3, "- BRD-1 Summary.\n- BRD-2 Changed generated body.\n"),
    ] {
        log.push(Envelope {
            seq: Seq(log.last().unwrap().seq.0 + 1),
            at,
            by: Actor::Agent(f.ceo),
            event,
        });
    }
    state = ProjectState::fold(&log).unwrap();
    assert_eq!(state.spec_entity(id).unwrap().spec.body, spec.body);
    let generated = state.spec_entity(item(&state, "BRD-2")).unwrap();
    assert_eq!(generated.spec.body, "BRD-2 Changed generated body.");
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

#[test]
fn a_rewrite_that_omits_a_generated_item_removes_it_and_keeps_the_rest() {
    let mut state = scene();
    let gone = item(&state, "BRD-2");
    let kept = item(&state, "BRD-1");
    push(
        &mut state,
        write(3, "- BRD-1 The builder controls the team.\n"),
    );
    assert!(
        state.spec_entity(gone).is_none(),
        "the document no longer says BRD-2"
    );
    assert_eq!(
        state.spec_entity(kept).map(|s| s.spec.revision),
        Some(3),
        "an item the document still says keeps its id and takes the new revision"
    );
}

#[test]
fn a_rewrite_that_omits_a_curated_discussed_or_linked_item_keeps_it() {
    let mut state = scene();
    let curated = item(&state, "BRD-1");
    let mut spec = state.spec_entity(curated).unwrap().spec.clone();
    spec.title = "Builder control".into();
    push(&mut state, ProjectEvent::SpecificationWritten(spec));

    let discussed = item(&state, "BRD-2");
    push(
        &mut state,
        ProjectEvent::Commented(Comment {
            id: CommentId::from_u128(9877),
            on: Target::Spec(discussed),
            by: Party::Agent(fernleaf().ceo),
            body: "Keep this in the document.".into(),
            in_reply_to: None,
            at: None,
            mentions: Vec::new(),
            evidence: Vec::new(),
            stop: false,
        }),
    );
    push(&mut state, write(3, "- BRD-3 Something else.\n"));
    assert!(
        state.spec_entity(curated).is_some(),
        "an individually written item stays"
    );
    assert!(
        state.spec_entity(discussed).is_some(),
        "an item with a thread stays"
    );
}

#[test]
fn a_generated_item_a_task_links_by_id_is_kept_by_a_rewrite_that_omits_it() {
    let mut state = scene();
    let linked = item(&state, "BRD-2");
    push(
        &mut state,
        ProjectEvent::TaskOpened {
            task: x100_core::task::Task {
                id: x100_core::id::TaskId::from_u128(7700),
                title: "Link a generated item".into(),
                ask: "Keep the link.".into(),
                part: None,
                raised_by: Party::Agent(fernleaf().ceo),
                attachments: Vec::new(),
                parent: None,
                serves: None,
                also_serves: Vec::new(),
                spec_ids: vec![linked],
                codebases: Vec::new(),
            },
            opening: x100_core::task::Opening::Raised,
        },
    );
    push(&mut state, write(3, "- BRD-3 Something else.\n"));
    assert!(
        state.spec_entity(linked).is_some(),
        "a task still links the item, so its id must keep resolving"
    );
}

#[test]
fn a_generated_item_named_again_after_it_was_omitted_comes_back_once_under_its_code() {
    let mut state = scene();
    push(
        &mut state,
        write(3, "- BRD-1 The builder controls the team.\n"),
    );
    push(&mut state, write(4, BODY));
    let codes: Vec<_> = state
        .specs_in_doc(SpecDocId::legacy(SpecKind::Brd))
        .into_iter()
        .filter_map(|s| s.spec.code.clone())
        .collect();
    assert_eq!(
        codes.iter().filter(|c| *c == "BRD-2").count(),
        1,
        "{codes:?}"
    );
    assert_eq!(
        codes.iter().filter(|c| *c == "BRD-1").count(),
        1,
        "{codes:?}"
    );
}
