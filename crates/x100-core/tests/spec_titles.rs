//! Titles of specifications: how a line item is titled, the admission of a written spec with no
//! title or only its code, and that a generated item takes its title from its own words.

use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::{Corrupt, ProjectState};
use x100_core::id::{SpecDocId, SpecId};
use x100_core::party::Actor;
use x100_core::spec::{
    SpecKind, SpecRevision, SpecStatus, Specification, title_of, untitled_items,
};
use x100_core::testing::fernleaf;

fn write(revision: u32, body: &str) -> ProjectEvent {
    ProjectEvent::SpecWritten(SpecRevision {
        kind: SpecKind::Brd,
        author: fernleaf().ceo,
        revision,
        status: SpecStatus::Draft,
        body: body.into(),
    })
}

fn envelope(state: &ProjectState, event: ProjectEvent) -> Envelope<ProjectEvent> {
    let f = fernleaf();
    Envelope {
        seq: Seq(state.seq().unwrap().0 + 1),
        at: f.log.last().unwrap().at,
        by: Actor::Agent(f.ceo),
        event,
    }
}

#[test]
fn a_line_item_is_titled_by_its_words_after_its_code_and_separator() {
    assert_eq!(
        title_of("BRD-1: The builder controls its team."),
        "The builder controls its team."
    );
    assert_eq!(
        title_of("BRD-12 The daemon owns state."),
        "The daemon owns state."
    );
    assert_eq!(title_of("PRD-3 - Stop every worker."), "Stop every worker.");
    assert_eq!(
        title_of("Stop every worker."),
        "Stop every worker.",
        "no code, the whole text"
    );
    assert_eq!(title_of("BRD-1"), "", "a code alone has no title");
    assert_eq!(
        title_of("BRD-1:"),
        "",
        "a code and a separator have no title"
    );
    assert_eq!(title_of("  BRD-1 -  "), "", "spaces are not a title");
}

#[test]
fn a_written_line_with_no_title_is_found_with_its_line_number() {
    let rev = SpecRevision {
        kind: SpecKind::Brd,
        author: fernleaf().ceo,
        revision: 1,
        status: SpecStatus::Draft,
        body: "# BRD\n- BRD-1\n- BRD-2: The daemon owns state.\n- Stop every worker.\n".into(),
    };
    let untitled: Vec<usize> = untitled_items(&rev).iter().map(|i| i.line).collect();
    assert_eq!(untitled, [2], "only the code-only line is untitled");
}

#[test]
fn a_write_with_a_code_only_line_is_refused_at_admission_and_a_historical_one_still_folds() {
    let f = fernleaf();
    let state = ProjectState::fold(&f.log).unwrap();
    let bad = envelope(&state, write(1, "- BRD-1\n"));
    let err = state.clone().admit(&bad).expect_err("a title is needed");
    assert!(
        matches!(&err.cause, Corrupt::Untitled(why) if why.contains("line 1") && why.contains("BRD-1")),
        "{err:?}"
    );
    // The same event, as an earlier build wrote it, still folds, so the log reads as it did.
    let mut replay = state.clone();
    replay
        .apply(&bad)
        .expect("a log written before the rule still reads");
}

#[test]
fn an_individually_written_spec_with_no_title_or_only_its_code_is_refused_at_admission() {
    let f = fernleaf();
    let state = ProjectState::fold(&f.log).unwrap();
    let spec = |title: &str, code: Option<&str>| Specification {
        id: SpecId::from_u128(777),
        doc: SpecDocId::legacy(SpecKind::Brd),
        code: code.map(str::to_owned),
        title: title.into(),
        body: "Something.".into(),
        category: "Organisation".into(),
        subcategory: None,
        order: 0,
        status: SpecStatus::Draft,
        author: Some(f.ceo),
        revision: 1,
    };
    for (title, code) in [
        ("", Some("BRD-7")),
        ("BRD-7", Some("BRD-7")),
        ("brd-7", Some("BRD-7")),
        ("**BRD-7**", None),
        ("BRD-7,", Some("BRD-7")),
    ] {
        let event = ProjectEvent::SpecificationWritten(spec(title, code));
        let err = state
            .clone()
            .admit(&envelope(&state, event))
            .expect_err("a title in words is needed");
        assert!(
            matches!(err.cause, Corrupt::Untitled(_)),
            "{title:?}: {err:?}"
        );
    }
    let titled =
        ProjectEvent::SpecificationWritten(spec("The builder controls its team.", Some("BRD-7")));
    state
        .clone()
        .admit(&envelope(&state, titled))
        .expect("a title in words is admitted");
}

#[test]
fn a_generated_item_takes_its_title_from_its_words_and_a_curated_title_survives_a_rewrite() {
    let f = fernleaf();
    let mut state = ProjectState::fold(&f.log).unwrap();
    let body = "- BRD-1: The builder controls the team.\n- BRD-2 The daemon owns state.\n";
    let e = envelope(&state, write(2, body));
    state.apply(&e).unwrap();
    let doc = SpecDocId::legacy(SpecKind::Brd);
    let by_code = |state: &ProjectState, code: &str| {
        state
            .specs_in_doc(doc)
            .into_iter()
            .find(|s| s.spec.code.as_deref() == Some(code))
            .unwrap()
            .spec
            .clone()
    };
    let generated = by_code(&state, "BRD-1");
    assert_eq!(
        generated.title, "The builder controls the team.",
        "not the code"
    );
    assert_ne!(
        generated.title, generated.category,
        "distinct from the category"
    );

    // A curated title, written individually, survives a rewrite that says the item differently.
    let mut curated = generated.clone();
    curated.title = "Builder control and acceptance".into();
    curated.revision += 1;
    let e = envelope(&state, ProjectEvent::SpecificationWritten(curated.clone()));
    state.apply(&e).unwrap();
    let e = envelope(
        &state,
        write(
            3,
            "- BRD-1: A shorter summary.\n- BRD-2 The daemon owns state.\n",
        ),
    );
    state.apply(&e).unwrap();
    assert_eq!(by_code(&state, "BRD-1").title, curated.title);
}

#[test]
fn a_wrapped_code_is_read_as_the_parser_reads_it_and_its_closing_markers_are_no_title() {
    assert_eq!(
        title_of("**BRD-1**"),
        "",
        "a formatted code alone is untitled"
    );
    assert_eq!(
        title_of("**BRD-1** The daemon owns state."),
        "The daemon owns state."
    );
    assert_eq!(title_of("_BRD-2_: Keep it."), "Keep it.");
    assert_eq!(title_of("`BRD-3` Use it."), "Use it.");
    assert_eq!(
        title_of("*Important* thing"),
        "*Important* thing",
        "no code, the text as written"
    );
    let rev = SpecRevision {
        kind: SpecKind::Brd,
        author: fernleaf().ceo,
        revision: 1,
        status: SpecStatus::Draft,
        body: "- **BRD-1**\n- **BRD-2** The daemon owns state.\n".into(),
    };
    let untitled: Vec<usize> = untitled_items(&rev).iter().map(|i| i.line).collect();
    assert_eq!(untitled, [1], "the wrapped code-only line is refused");
}

#[test]
fn a_same_code_rewrite_refreshes_a_generated_title_and_keeps_a_curated_one() {
    let f = fernleaf();
    let mut state = ProjectState::fold(&f.log).unwrap();
    let doc = SpecDocId::legacy(SpecKind::Brd);
    let by_code = |state: &ProjectState| {
        state
            .specs_in_doc(doc)
            .into_iter()
            .find(|s| s.spec.code.as_deref() == Some("BRD-1"))
            .unwrap()
            .spec
            .clone()
    };
    let e = envelope(&state, write(2, "- BRD-1: The old words.\n"));
    state.apply(&e).unwrap();
    assert_eq!(by_code(&state).title, "The old words.");

    // The same code, reworded in the Markdown: the generated title follows the words.
    let e = envelope(&state, write(3, "- BRD-1: The new words.\n"));
    state.apply(&e).unwrap();
    assert_eq!(by_code(&state).title, "The new words.");

    // A curated title, written individually, stays through the next rewrite of the same code.
    let mut curated = by_code(&state);
    curated.title = "Builder control".into();
    curated.revision += 1;
    let e = envelope(&state, ProjectEvent::SpecificationWritten(curated));
    state.apply(&e).unwrap();
    let e = envelope(&state, write(4, "- BRD-1: Yet other words.\n"));
    state.apply(&e).unwrap();
    assert_eq!(by_code(&state).title, "Builder control");
}

#[test]
fn a_title_keeps_its_own_punctuation_and_markup() {
    for title in [
        "(Optional) checks",
        "[setup](setup.md)",
        "*Important*",
        "Use `git`",
    ] {
        assert_eq!(title_of(&format!("**BRD-1**: {title}")), title);
    }
    assert_eq!(title_of("[BRD-1], Ready"), "Ready");
    assert_eq!(title_of("BRD-1,"), "");
}
