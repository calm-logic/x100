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

fn comment(id: u128, on: Target) -> ProjectEvent {
    ProjectEvent::Commented(Comment {
        id: CommentId::from_u128(id),
        on,
        by: Party::Agent(fernleaf().ceo),
        body: format!("Comment {id}."),
        in_reply_to: None,
        at: None,
        mentions: Vec::new(),
        evidence: Vec::new(),
        stop: false,
    })
}

#[test]
fn a_rewrite_follows_a_relink_and_drops_the_item_a_task_replaced() {
    let mut state = scene();
    let first = item(&state, "BRD-1");
    let second = item(&state, "BRD-2");
    let task = x100_core::id::TaskId::from_u128(7800);
    push(
        &mut state,
        ProjectEvent::TaskOpened {
            task: x100_core::task::Task {
                id: task,
                title: "Replace a link".into(),
                ask: "Relink it.".into(),
                part: None,
                raised_by: Party::Agent(fernleaf().ceo),
                attachments: Vec::new(),
                parent: None,
                serves: None,
                also_serves: Vec::new(),
                spec_ids: vec![first],
                codebases: Vec::new(),
            },
            opening: x100_core::task::Opening::Raised,
        },
    );
    // The holder's relink is an override: the opening list still names BRD-1, but the task now
    // serves BRD-2, which is a generated item named by its legacy id.
    push(
        &mut state,
        ProjectEvent::Task {
            task,
            event: x100_core::task::TaskEvent::SpecIdsSet(vec![second]),
        },
    );
    assert_eq!(state.task(task).unwrap().spec_ids(), &[second]);

    push(&mut state, write(3, "- BRD-3 Something else.\n"));
    assert!(
        state.spec_entity(second).is_some(),
        "the relinked item is still served, so it stays"
    );
    assert!(
        state.spec_entity(first).is_none(),
        "the link it replaced no longer keeps the item"
    );

    state = serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
    push(&mut state, write(4, "- BRD-4 Again.\n"));
    assert!(state.spec_entity(second).is_some(), "after a snapshot too");
}

#[test]
fn comments_through_both_entry_points_share_one_thread_across_rewrites_and_snapshots() {
    let mut state = scene();
    let by_code = item(&state, "BRD-1");
    let by_id = item(&state, "BRD-2");
    let via_code = Target::SpecItem {
        spec: SpecKind::Brd,
        item: "BRD-1".into(),
    };
    push(&mut state, comment(9901, via_code.clone()));
    push(&mut state, comment(9902, Target::Spec(by_code)));
    push(
        &mut state,
        comment(
            9903,
            Target::SpecItem {
                spec: SpecKind::Brd,
                item: "BRD-2".into(),
            },
        ),
    );
    push(&mut state, comment(9904, Target::Spec(by_id)));

    let both = state.thread(Target::Spec(by_code)).unwrap().to_vec();
    assert_eq!(both.len(), 2, "one thread, whichever way it is named");
    assert_eq!(state.thread(via_code.clone()).unwrap(), both.as_slice());
    assert_eq!(state.thread(Target::Spec(by_id)).unwrap().len(), 2);

    // A rewrite that omits both items keeps them, with their threads.
    push(&mut state, write(3, "- BRD-4 Something else.\n"));
    assert_eq!(state.thread(via_code.clone()).unwrap(), both.as_slice());
    assert_eq!(state.thread(Target::Spec(by_id)).unwrap().len(), 2);

    // A snapshot, which replay also reads, keeps the same single thread.
    state = serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
    push(&mut state, write(4, "- BRD-5 Again.\n"));
    assert_eq!(state.thread(via_code).unwrap(), both.as_slice());
    assert_eq!(
        state.thread(Target::Spec(by_code)).unwrap(),
        both.as_slice()
    );
    assert_eq!(state.thread(Target::Spec(by_id)).unwrap().len(), 2);
}

fn append(log: &mut Vec<Envelope<ProjectEvent>>, event: ProjectEvent) {
    let last = log.last().unwrap();
    let envelope = Envelope {
        seq: Seq(last.seq.0 + 1),
        at: last.at,
        by: Actor::Daemon,
        event,
    };
    log.push(envelope);
}

#[test]
fn comments_through_both_entry_points_replay_from_the_log_into_one_thread() {
    // The log as a daemon stored it, folded from the start, not a snapshot of a fold.
    let mut log = fernleaf().log;
    append(&mut log, write(2, BODY));
    let folded = ProjectState::fold(&log).unwrap();
    let first = item(&folded, "BRD-1");
    append(
        &mut log,
        comment(
            9911,
            Target::SpecItem {
                spec: SpecKind::Brd,
                item: "BRD-1".into(),
            },
        ),
    );
    append(&mut log, comment(9912, Target::Spec(first)));
    append(&mut log, write(3, "- BRD-3 Something else.\n"));

    let replayed = ProjectState::fold(&log).unwrap();
    let thread = replayed.thread(Target::Spec(first)).unwrap();
    assert_eq!(thread.len(), 2, "both comments, in one thread: {thread:?}");
    assert_eq!(
        replayed
            .thread(Target::SpecItem {
                spec: SpecKind::Brd,
                item: "BRD-1".into(),
            })
            .unwrap(),
        thread,
        "the item named by its code reads the same thread"
    );
    assert!(replayed.spec_entity(first).is_some(), "kept by its thread");
}

#[test]
fn a_task_line_link_keeps_its_record_and_whole_or_section_links_keep_nothing() {
    use x100_core::spec::SpecPart;
    let mut state = scene();
    let linked = item(&state, "BRD-2");
    let omitted = item(&state, "BRD-1");
    let open = |state: &mut ProjectState, id: u128, serves: Option<SpecPart>| {
        push(
            state,
            ProjectEvent::TaskOpened {
                task: x100_core::task::Task {
                    id: x100_core::id::TaskId::from_u128(id),
                    title: format!("Serve {id}"),
                    ask: "Keep the link.".into(),
                    part: None,
                    raised_by: Party::Agent(fernleaf().ceo),
                    attachments: Vec::new(),
                    parent: None,
                    serves,
                    also_serves: Vec::new(),
                    spec_ids: Vec::new(),
                    codebases: Vec::new(),
                },
                opening: x100_core::task::Opening::Raised,
            },
        );
    };
    // A line-item link, as a task names it in its serves (not an id).
    let line = SpecPart {
        spec: SpecKind::Brd,
        section: None,
        item: Some("BRD-2".into()),
    };
    open(&mut state, 7810, Some(line));
    // A whole-document link and a section link name no line.
    open(
        &mut state,
        7811,
        Some(SpecPart {
            spec: SpecKind::Brd,
            section: None,
            item: None,
        }),
    );
    open(
        &mut state,
        7812,
        Some(SpecPart {
            spec: SpecKind::Brd,
            section: Some("Rules".into()),
            item: None,
        }),
    );

    push(&mut state, write(3, "- BRD-3 Something else.\n"));
    assert!(
        state.spec_entity(linked).is_some(),
        "a task names the line, so its record stays resolvable through the rewrite"
    );
    assert!(
        state.spec_entity(omitted).is_none(),
        "whole-document and section links keep no line: its record is removed"
    );
    assert_eq!(
        state
            .task(x100_core::id::TaskId::from_u128(7810))
            .unwrap()
            .spec_links()[0]
            .item
            .as_deref(),
        Some("BRD-2"),
        "the task still names the line"
    );

    // A rewrite that names the line again keeps the same record, under its code.
    push(&mut state, write(4, "- BRD-2 The daemon owns state.\n"));
    assert_eq!(
        state.spec_entity(linked).unwrap().spec.code.as_deref(),
        Some("BRD-2")
    );
}
