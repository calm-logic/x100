use super::*;
use x100_core::id::SpecDocId;

fn calls(text: &str) -> [ToolCall; 2] {
    [
        ToolCall::WriteSpec {
            spec: SpecKind::Brd,
            status: SpecStatus::Draft,
            body: text.into(),
        },
        ToolCall::UpsertSpec {
            id: None,
            doc: SpecDocId::legacy(SpecKind::Brd),
            code: None,
            title: "A requirement".into(),
            body: text.into(),
            category: "Rules".into(),
            subcategory: None,
            order: None,
            status: SpecStatus::Draft,
        },
    ]
}

fn reply(s: &Scene, call: &ToolCall) -> serde_json::Value {
    let plan = s
        .call(s.f.ceo, call)
        .expect("advisory warnings do not refuse curation");
    assert_eq!(plan.events.len(), 1, "the write still produces its event");
    let events: Vec<_> = plan.events.into_iter().map(|(_, e)| e).collect();
    serde_json::from_str(&crate::tools::reply(call, &events)).unwrap()
}

#[test]
fn both_spec_tools_warn_on_sections_build_status_and_evidence_paragraphs() {
    let s = scene();
    for text in [
        "## State of the build",
        "## Later",
        "## Open",
        "## Next",
        "**Status.** The renderer works.",
        "Not built",
        "Built, fake harness only",
        "Partial",
        "Working (real model)",
        "A mobile client (after v1).",
        "Built on 2026-11-29.",
        "Landed on 2026-11-29.",
        "**As built (2026-11-29).** The renderer works.",
        "2026-11-29: the viewer landed.",
        "**Evidence.** Checked on Linux.",
    ] {
        for call in calls(text) {
            let out = reply(&s, &call);
            assert_eq!(
                out["warnings"].as_array().map(Vec::len),
                Some(1),
                "{call:?}: {out}"
            );
        }
    }
}

#[test]
fn upsert_checks_its_title_and_taxonomy_for_build_state_sections() {
    let s = scene();
    for field in 0..3 {
        let [_, mut call] = calls("A requirement.");
        let ToolCall::UpsertSpec {
            title,
            category,
            subcategory,
            ..
        } = &mut call
        else {
            unreachable!()
        };
        match field {
            0 => *title = "State of the build".into(),
            1 => *category = "Open work".into(),
            _ => *subcategory = Some("Next".into()),
        }
        assert!(reply(&s, &call)["warnings"].is_array(), "{call:?}");
    }
}

#[test]
fn both_spec_tools_warn_on_open_items_and_undecided_work() {
    let s = scene();
    for label in [
        "Open",
        "Next",
        "Later",
        "TODO",
        "Pending",
        "Future",
        "Planned",
        "Backlog",
        "Ideas",
        "Questions",
    ] {
        for call in calls(&format!("- BRD-100 {label}: add a viewer.")) {
            assert!(reply(&s, &call)["warnings"].is_array(), "{call:?}");
        }
    }
    for text in [
        "The renderer is not done.",
        "The provider is undecided.",
        "The viewer is not implemented.",
        "The API is to be decided.",
    ] {
        for call in calls(text) {
            assert!(reply(&s, &call)["warnings"].is_array(), "{call:?}");
        }
    }
}

#[test]
fn design_marks_and_requirements_do_not_warn_in_either_spec_tool() {
    let s = scene();
    for text in [
        "**decided** Use an event log.",
        "**proposed** Render a diagram offline.",
        "decided by the owner on 2026-11-29: titles are required.",
        "Open source software can be used.",
        "Evidence is read by file id.",
        "The builder opens the next task.",
    ] {
        for call in calls(text) {
            let out = reply(&s, &call);
            assert!(out.get("warnings").is_none(), "{call:?}: {out}");
        }
    }
}

#[test]
fn a_bullet_of_progress_prose_warns_and_the_write_still_goes_through() {
    let s = scene();
    for text in [
        "- Pending review on the storage engine",
        "* Next, the storage engine is reviewed.",
        "- Open: the storage engine review.",
    ] {
        for call in calls(text) {
            let out = reply(&s, &call);
            assert_eq!(
                out["warnings"].as_array().map(Vec::len),
                Some(1),
                "{call:?}: {out}"
            );
        }
    }
    // A requirement that names the storage engine, with no progress word, does not warn.
    for call in calls("- The storage engine persists every event.") {
        let out = reply(&s, &call);
        assert!(out.get("warnings").is_none(), "{call:?}: {out}");
    }
}

#[test]
fn a_write_with_a_line_that_has_no_title_is_refused_with_its_line_and_an_example() {
    let s = scene();
    let [write, _] = calls("# BRD\n- BRD-1\n- BRD-2: The daemon owns state.\n");
    let why = s.refused(s.f.ceo, &write);
    assert!(why.contains("line 2") && why.contains("`BRD-1`"), "{why}");
    assert!(
        why.contains("- BRD-1: The builder controls its team."),
        "the example names the form to write: {why}"
    );
}

#[test]
fn an_upsert_whose_title_is_only_its_code_is_refused_and_one_in_words_is_not() {
    let s = scene();
    let [_, base] = calls("A requirement.");
    let ToolCall::UpsertSpec {
        id,
        doc,
        subcategory,
        body,
        category,
        order,
        status,
        ..
    } = base
    else {
        unreachable!()
    };
    let with = |title: &str| ToolCall::UpsertSpec {
        id,
        doc,
        code: Some("BRD-7".into()),
        title: title.into(),
        body: body.clone(),
        category: category.clone(),
        subcategory: subcategory.clone(),
        order,
        status,
    };
    let why = s.refused(s.f.ceo, &with("brd-7"));
    assert!(why.contains("only the code"), "{why}");
    assert!(
        s.call(s.f.ceo, &with("The builder controls its team."))
            .is_ok(),
        "a title in words is written"
    );
}
