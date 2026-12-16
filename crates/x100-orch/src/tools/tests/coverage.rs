use x100_core::event::ProjectEvent;
use x100_core::evidence::{EvidenceItem, EvidenceKind};
use x100_core::git::CommitId;
use x100_core::id::{EnvironmentId, EvidenceId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::party::{Actor, Party};
use x100_core::review::{ChangeSummary, Changed, FileStatus};
use x100_core::task::{Covered, Ran, TaskEvent};
use x100_core::tool::{AgentOutcome, ToolCall};

use super::{Scene, link, scene};

fn report(task: TaskId, coverage: Vec<Covered>) -> ToolCall {
    ToolCall::Report {
        post: None,
        task,
        outcome: AgentOutcome::Completed,
        summary: "Converter done.".into(),
        no_evidence: None,
        evidence: vec![],
        coverage,
    }
}

fn covered(requirement: &str, spec: Option<&str>, met: bool) -> Covered {
    Covered {
        requirement: requirement.into(),
        spec: spec.map(Into::into),
        met,
        how: "converted a sample of my own".into(),
        evidence: vec![],
        ran: Some(Ran {
            command: "cargo test convert".into(),
            result: "12 passed".into(),
        }),
    }
}

fn linked(s: &mut Scene) {
    linked_to(
        s,
        vec![
            link("specs/export.md#prd-3"),
            link("specs/export.md#prd-4-tables-kept"),
        ],
    );
}

fn linked_to(s: &mut Scene, links: Vec<x100_core::spec::SpecLink>) {
    let mut state = s.state.clone();
    let mut seq = state.seq().unwrap().0;
    s.append(
        &mut state,
        &mut seq,
        vec![(
            Actor::Agent(s.f.tech),
            ProjectEvent::Task {
                task: s.f.api,
                event: TaskEvent::SpecsSet(links),
            },
        )],
        false,
    );
    s.state = state;
}

#[test]
fn a_report_that_leaves_out_a_linked_spec_item_is_refused_naming_it() {
    let mut s = scene();
    linked(&mut s);
    let (backend, api) = (s.f.backend, s.f.api);
    let refused = s.refused(backend, &report(api, vec![]));
    assert!(
        refused.contains("\"specs/export.md#prd-3\"")
            && refused.contains("\"specs/export.md#prd-4-tables-kept\""),
        "{refused}"
    );
    let one = s.refused(
        backend,
        &report(
            api,
            vec![covered(
                "Non-Latin text",
                Some("specs/export.md#prd-3"),
                true,
            )],
        ),
    );
    assert!(!one.contains("prd-3"), "{one}");
    assert!(one.contains("specs/export.md#prd-4-tables-kept"), "{one}");
    let both = vec![
        covered("Non-Latin text", Some("specs/export.md#prd-3"), true),
        covered("Tables", Some("specs/export.md#PRD-4-tables-kept"), false),
    ];
    s.call(backend, &report(api, both.clone()))
        .expect("every linked item is covered");
    let mut made_up = both;
    made_up[0].evidence = vec![EvidenceId::from_u128(0xe71)];
    let refused = s.refused(backend, &report(api, made_up));
    assert!(refused.contains("names evidence evi_"), "{refused}");
    let failed = ToolCall::Report {
        post: None,
        task: api,
        outcome: AgentOutcome::Failed {
            reason: "Blocked.".into(),
        },
        summary: "Blocked.".into(),
        no_evidence: None,
        evidence: vec![],
        coverage: vec![],
    };
    s.call(backend, &failed).expect("a failed report goes");
}

#[test]
fn a_bare_anchor_covers_no_link_and_two_files_sharing_an_anchor_each_need_their_own_entry() {
    let mut s = scene();
    let (web, api_spec) = (
        "specs/web.md#acceptance-criteria",
        "specs/api.md#acceptance-criteria",
    );
    linked_to(&mut s, vec![link(web), link(api_spec)]);
    let (backend, api) = (s.f.backend, s.f.api);
    for bare in ["acceptance-criteria", "#acceptance-criteria"] {
        let refused = s.refused(
            backend,
            &report(api, vec![covered("Both", Some(bare), true)]),
        );
        assert!(
            refused.contains(&format!("`{bare}`")) && refused.contains("path#anchor"),
            "{refused}"
        );
    }
    let one = s.refused(backend, &report(api, vec![covered("Web", Some(web), true)]));
    assert!(
        one.contains(&format!("\"{api_spec}\"")) && !one.contains(&format!("\"{web}\"")),
        "{one}"
    );
    s.call(
        backend,
        &report(
            api,
            vec![
                covered("Web", Some(web), true),
                covered("API", Some(api_spec), true),
            ],
        ),
    )
    .expect("each file's heading has its own entry");
}

#[test]
fn an_entry_covers_a_link_that_resolves_to_the_same_heading() {
    let mut s = scene();
    linked_to(&mut s, vec![link("specs/export.md#PRD-3")]);
    s.with_spec(
        "specs/export.md",
        "# Export\n## PRD-3: Non-Latin text\n## PRD-4: Tables kept\n",
    );
    let (backend, api) = (s.f.backend, s.f.api);
    s.call(
        backend,
        &report(
            api,
            vec![covered(
                "Text",
                Some("specs/export.md#prd-3-non-latin-text"),
                true,
            )],
        ),
    )
    .expect("the entry names the heading the link resolves to");
    let other = s.refused(
        backend,
        &report(
            api,
            vec![covered(
                "Tables",
                Some("specs/export.md#prd-4-tables-kept"),
                true,
            )],
        ),
    );
    assert!(other.contains("\"specs/export.md#PRD-3\""), "{other}");
}

#[test]
fn with_specs_off_a_report_needs_no_spec_coverage() {
    use x100_core::project::SettingChange;
    let mut s = scene();
    linked(&mut s);
    let mut state = s.state.clone();
    let mut seq = state.seq().unwrap().0;
    s.append(
        &mut state,
        &mut seq,
        vec![(
            Actor::Builder,
            ProjectEvent::SettingChanged(SettingChange::Specs(false)),
        )],
        false,
    );
    let (backend, api) = (s.f.backend, s.f.api);
    let refused = s.refused(backend, &report(api, vec![]));
    assert!(refused.contains("specs/export.md#prd-3"), "{refused}");
    s.state = state;
    s.call(backend, &report(api, vec![]))
        .expect("with specs off no linked heading is asked for");
}

#[test]
fn the_reviewer_sees_an_item_not_met_first_and_the_merge_request() {
    let mut s = scene();
    linked(&mut s);
    let (backend, tech, api) = (s.f.backend, s.f.tech, s.f.api);
    let evidence = EvidenceItem {
        id: EvidenceId::from_u128(0xe7),
        task: api,
        comment: None,
        captured_on: EnvironmentId::from_u128(1),
        by: Party::Agent(backend),
        kind: EvidenceKind::CommandLog {
            command: "./convert sample-ja.md".into(),
            exit_code: Some(0),
        },
        file: None,
        summary: "Japanese text converts".into(),
    };
    let mut state = s.state.clone();
    let mut seq = state.seq().unwrap().0;
    s.append(
        &mut state,
        &mut seq,
        vec![(
            Actor::Agent(backend),
            ProjectEvent::EvidenceRecorded(evidence.clone()),
        )],
        false,
    );
    s.state = state;
    let mut met = covered(
        "Non-Latin text converts",
        Some("specs/export.md#prd-3"),
        true,
    );
    met.evidence = vec![evidence.id];
    met.ran = None;
    let unmet = covered(
        "Tables kept",
        Some("specs/export.md#prd-4-tables-kept"),
        false,
    );
    let plan = s
        .call(backend, &report(api, vec![met, unmet]))
        .expect("covered");
    let changed: Vec<Changed> = (0..14)
        .map(|n| Changed {
            path: format!("src/f{n}.rs"),
            old_path: None,
            status: if n == 0 {
                FileStatus::Deleted
            } else {
                FileStatus::Modified
            },
            added: Some(n),
            removed: Some(1),
            page: 0,
        })
        .collect();
    let change = ChangeSummary::of(
        format!("x100/{backend}-{api}"),
        CommitId("b".repeat(40)),
        CommitId("c".repeat(40)),
        &changed,
    );
    let events = plan
        .events
        .into_iter()
        .map(|(by, mut e)| {
            if let ProjectEvent::Task {
                event: TaskEvent::Reported(r),
                ..
            } = &mut e
            {
                r.change = Some(Box::new(change.clone()));
            }
            (by, e)
        })
        .collect();
    let mut state = s.state.clone();
    let mut seq = state.seq().unwrap().0;
    s.append(&mut state, &mut seq, events, false);
    let text = crate::pack::describe(&state, tech, &InboxItem::Report { task: api });
    let unmet_at = text
        .find("NOT MET: Tables kept (specs/export.md#prd-4-tables-kept)")
        .expect(&text);
    let met_at = text
        .find("met: Non-Latin text converts (specs/export.md#prd-3)")
        .expect(&text);
    assert!(unmet_at < met_at, "the item not met comes first: {text}");
    for words in [
        "Coverage, 1 of 2 NOT MET:",
        "Shown by: evi_",
        "Shown by: ran `cargo test convert`: 12 passed.",
        &format!(
            "Merge request: x100/{backend}-{api} at cccccccccccc, against main at bbbbbbbbbbbb: 14 files, +91 -14."
        ),
        "  src/f0.rs deleted +0 -1",
        "  src/f4.rs modified +4 -1",
        "  and 9 more files, +81 -9, not listed.",
        "`read_merge_request`",
        "Read the merge request before you accept",
    ] {
        assert!(text.contains(words), "{words:?} is not in: {text}");
    }
    assert!(!text.contains("src/f5.rs"), "{text}");
    assert!(!text.contains("git diff "), "{text}");
}

#[test]
fn only_a_delegator_above_the_task_reads_its_merge_request() {
    let s = scene();
    let api = s.f.api;
    let call = ToolCall::ReadMergeRequest {
        task: api,
        page: None,
        file: None,
    };
    for outside in [s.f.backend, s.f.product] {
        let said = s.refused(outside, &call);
        assert!(said.contains("you did not delegate task"), "{said}");
    }
    for reader in [s.f.tech, s.f.lead] {
        let said = s.refused(reader, &call);
        assert!(said.contains("did not read the repository"), "{said}");
    }
}

#[test]
fn the_tool_texts_carry_the_review_coverage_and_hard_input_rules() {
    use crate::tools::{HARD_INPUTS, Tool};
    let review = Tool::Review.description();
    for words in [
        "Read the merge request before you accept",
        "`read_merge_request`",
        "send back any required item not met, missing, or with no evidence",
        "Refuse a diff that deletes work outside the task's scope.",
        "If you cannot see the work, that is an x100 blocker for the builder, never a reason to \
         accept: tell the builder with `cannot_see`, which gives no verdict.",
        "Give your verdict on the one task this Review run reviews; it is final.",
    ] {
        assert!(review.contains(words), "{words:?} is not in: {review}");
    }
    let report = Tool::Report.description();
    for words in [
        "Completed work gives `coverage`",
        "every spec heading the task links, by its `path#anchor` in `spec` (a report that \
         leaves one out is refused)",
        "with inputs of your own and not only the happy path",
        "A known limit that breaks something the ask requires is not met, not a footnote.",
    ] {
        assert!(report.contains(words), "{words:?} is not in: {report}");
    }
    for tool in [Tool::Delegate, Tool::Task] {
        assert!(
            tool.description().contains(HARD_INPUTS),
            "{} does not name the hard inputs",
            tool.name()
        );
    }
    assert!(!Tool::Report.description().contains(HARD_INPUTS));
    assert!(
        Tool::Delegate
            .description()
            .ends_with(x100_core::size::guidance()),
        "the tools that take a size still end with the scale"
    );
}
